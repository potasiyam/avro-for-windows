//! TSF text service: one concrete COM object implementing the text-input
//! processor entry point plus the thread-manager/focus/key-event sinks.
//! Key callbacks only parse the keystroke; every document mutation goes
//! through an edit session (the in-progress word lives in an
//! `ITfComposition`). The session gate fails OPEN: a stuck gate types Latin
//! via the base layout — recoverable; one that eats keys is a dead keyboard.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;

use avro_keyboard_parser::{Engine, EngineOptions};
use windows::core::{
    implement, ComObjectInner, ComObjectInterface, Interface, Ref, Result, BOOL, GUID,
};
use windows::Win32::Foundation::{E_INVALIDARG, E_NOINTERFACE, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleFileNameW;
use windows::Win32::System::Threading::{GetCurrentProcessId, GetCurrentThreadId};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, GetKeyState};
use windows::Win32::UI::TextServices::*;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumThreadWindows, GetAncestor, GetClassNameW, GetForegroundWindow, GetParent,
    GetWindowThreadProcessId, GA_ROOT,
};

use crate::edit_session::{EditRequestState, EditSession, SessionAction};
use crate::version::IAvroVersion;

/// Bounded per-service history of the roman source + engine options for
/// recently committed words. Pure side-channel for `ITfFnReconversion` (#176):
/// appending never changes normal commit semantics.
pub(crate) const MAX_RECONVERSION_HISTORY: usize = 16;
/// Bounded candidate snapshot: a single entry must not pin an unbounded
/// dictionary result, and the ring holds 16 of them (#191 finding 2).
const MAX_RECONVERSION_CANDIDATES: usize = 32;
const MAX_RECONVERSION_CANDIDATE_CHARS: usize = 128;

fn bounded_candidates(all: &[String]) -> Vec<String> {
    all.iter()
        .take(MAX_RECONVERSION_CANDIDATES)
        .map(|s| s.chars().take(MAX_RECONVERSION_CANDIDATE_CHARS).collect())
        .collect()
}

/// Seam input for the caption row (#163). Named fields instead of bare bools
/// so swapping `predicting` and `latin_preedit` at the call site is a
/// compile error, not a silently passing test.
struct CaptionInput<'a> {
    predicting: bool,
    latin_preedit: bool,
    buffer: &'a str,
    candidates: &'a [String],
}

/// Caption row of the candidate strip (#163): the Latin buffer is only a
/// useful caption when the "Latin preview while typing" setting is ON, and
/// only when it is not already one of the candidate rows. On the normal path
/// Engine::compose appends the raw English as the last row, so the caption
/// would duplicate it; the no-db/OnlyChar/`show_prev_window`-off early return
/// (`engine.rs` compose) builds only `[t1, t2]`, and that is the one path
/// where the ON caption can still appear. Predicting keeps its own window
/// content: no caption. An empty buffer reserves no caption height either.
fn latin_caption(input: CaptionInput<'_>) -> Option<&str> {
    if input.predicting || !input.latin_preedit || input.buffer.is_empty() {
        return None;
    }
    if input.candidates.iter().any(|c| c == input.buffer) {
        return None;
    }
    Some(input.buffer)
}

/// One committed word captured BEFORE `engine.commit()` clears the buffer.
/// `output` is the Bangla text that actually landed in the document — the
/// shell's "text covered by the range" contract is checked against it, so a
/// selection over an older/edited word is never silently replaced. `candidates`
/// is the exact commit-time list so `GetReconversion` never rebuilds it with a
/// throwaway engine that lacks the live DB/autocorrect (#191 finding 2).
#[derive(Clone)]
pub(crate) struct CommitSource {
    pub(crate) source: String,
    pub(crate) options: EngineOptions,
    pub(crate) output: String,
    pub(crate) candidates: Vec<String>,
}

/// Explicit advanced host overrides. The normal setting is global shaped vs
/// Latin preedit; an exact host-name list remains for known broken renderers.
/// Host exe name (lowercased file name) for log attribution — the debug
/// log is shared by every host process.
pub(crate) fn host_exe_for_log() -> &'static str {
    static CACHE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    CACHE
        .get_or_init(|| {
            let mut buf = [0u16; 512];
            // SAFETY: local buffer outlives the call; the API writes at most the buffer length passed and returns the length used.
            let len = unsafe { GetModuleFileNameW(None, &mut buf) } as usize;
            let exe = String::from_utf16_lossy(&buf[..len]).to_lowercase();
            exe.rsplit(['\\', '/'])
                .next()
                .unwrap_or_default()
                .to_string()
        })
        .as_str()
}

fn latin_preedit_host_override() -> bool {
    static CACHE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *CACHE.get_or_init(|| {
        let mut buf = [0u16; 512];
        // SAFETY: local buffer outlives the call; the API writes at most the buffer length passed and returns the length used.
        let len = unsafe { GetModuleFileNameW(None, &mut buf) } as usize;
        let exe = String::from_utf16_lossy(&buf[..len]).to_lowercase();
        let name = exe.rsplit(['\\', '/']).next().unwrap_or_default();
        let hosts = crate::settings::load_latin_preedit_hosts();
        hosts.iter().any(|h| name == *h)
    })
}

/// COM sink for composition lifecycle: the host calls `OnCompositionTerminated`
/// when IT cancels our composition (focus switch, app override) — see
/// `on_composition_terminated` for the external-abort-only semantics.
#[implement(ITfCompositionSink)]
struct CompositionSink {
    svc: *const TextService_Impl,
    /// Strong ref keeping `svc` valid: `OnCompositionTerminated` can arrive
    /// after `Deactivate` dropped the service's own sink reference (the
    /// service-side half of the cycle is released there, same as the langbar
    /// button). Same keep-alive discipline as CandidateUIElement/LangBarButton;
    /// the strong interface pins the object exactly like their IUnknown.
    #[allow(dead_code)]
    keep_alive: ITfTextInputProcessorEx,
}

impl ITfCompositionSink_Impl for CompositionSink_Impl {
    fn OnCompositionTerminated(
        &self,
        _ecwrite: u32,
        _composition: windows::core::Ref<ITfComposition>,
    ) -> Result<()> {
        // SAFETY: `svc` points at the TextService_Impl that created this child object; the child is kept alive by the service's IUnknown hold and TSF invokes it only on the service's apartment thread while that pointer is valid (see the constructor that received it).
        let svc = unsafe { &*self.svc };
        svc.on_composition_terminated();
        Ok(())
    }
}

/// Display-attribute provider (preedit styling): the host looks our
/// composition's `GUID_PROP_ATTRIBUTE` atom up through this interface.
/// Thin solid underline, host-default colors; see display_attr.rs.
impl ITfDisplayAttributeProvider_Impl for TextService_Impl {
    fn EnumDisplayAttributeInfo(&self) -> Result<IEnumTfDisplayAttributeInfo> {
        Ok(crate::display_attr::DisplayAttributeEnum::interface())
    }

    fn GetDisplayAttributeInfo(&self, guid: *const GUID) -> Result<ITfDisplayAttributeInfo> {
        let is_ours =
            // SAFETY: caller-supplied pointer, null-checked before the dereference (COM contract).
            unsafe { !guid.is_null() && *guid == crate::display_attr::DISPLAYATTR_INPUT };
        if !is_ours {
            return Err(E_INVALIDARG.into());
        }
        Ok(crate::display_attr::DisplayAttributeInfo::interface())
    }
}

/// Input-mode compartment sink: the thread-wide
/// `GUID_COMPARTMENT_KEYBOARD_OPENCLOSE` is the documented open/closed
/// switch for converting IMEs. Hosts set it to force Latin input (password
/// fields, kiosk surfaces); shell UI flips it on IME toggle.
impl ITfCompartmentEventSink_Impl for TextService_Impl {
    fn OnChange(&self, rguid: *const GUID) -> Result<()> {
        let guid =
            // SAFETY: caller-supplied pointer, null-checked before the dereference (COM contract).
            unsafe {
                if rguid.is_null() {
                    GUID::zeroed()
                } else {
                    *rguid
                }
            };
        if guid == GUID_COMPARTMENT_KEYBOARD_DISABLED {
            return self.on_keyboard_disabled_compartment_change();
        }
        let is_openclose = guid == GUID_COMPARTMENT_KEYBOARD_OPENCLOSE;
        if !is_openclose {
            return Ok(());
        }
        let comp = self.openclose.borrow().clone(); // bind first (hygiene)
        let Some(comp) = comp else {
            return Ok(());
        };
        // SAFETY: COM call on an interface obtained/validated above in the same function; out-params are locals; failures are handled, never unwrapped.
        let open = unsafe {
            comp.GetValue()
                .map(|v| variant_i32(&v) != Some(0))
                .unwrap_or(true)
        };
        if open == self.compartment_open.get() {
            return Ok(());
        }
        self.compartment_open.set(open);
        // Tray-mode mirror: the config exe's tray badge polls this value.
        crate::settings::publish_mode_open(open);
        self.sync_composed_mode();
        crate::alog!(
            "openclose compartment: {}",
            if open { "open" } else { "closed" }
        );
        self.refresh_langbar_icon();
        // #133 Ruling C: the pill mirrors the MODE state (accent open, slate
        // closed) - set by sync_composed_mode above from the composed truth,
        // not from the compartment alone: it stays visible in BOTH states as
        // the touch-discoverable way back into Bangla.
        if !open {
            // Closing mid-word: finalize (never lose the word), then the
            // pass-through gate in eat_key takes over.
            self.finalize_word_on_focus_loss("openclose close");
        }
        Ok(())
    }
}

/// Search-provider half: the TIP ITSELF is the function provider (MS
/// SampleIME pattern) — exposed per-thread via
/// `ITfSourceSingle::AdviseSingleSink` at Activate (no registry, no
/// category). Only the documented pair is served:
/// `GUID_NULL + IID_ITfFnSearchCandidateProvider`.
impl ITfFunctionProvider_Impl for TextService_Impl {
    fn GetType(&self) -> Result<GUID> {
        Ok(crate::CLSID_AVROKEYBOARD)
    }

    fn GetDescription(&self) -> Result<windows::core::BSTR> {
        Ok(windows::core::BSTR::from("Avro Keyboard functions"))
    }

    fn GetFunction(
        &self,
        rguid: *const GUID,
        riid: *const GUID,
    ) -> Result<windows::core::IUnknown> {
        // SAFETY: caller-supplied pointers, null-checked (zeroed fallback) before the copy.
        let guid = unsafe {
            if rguid.is_null() {
                GUID::zeroed()
            } else {
                *rguid
            }
        };
        let iid = unsafe {
            if riid.is_null() {
                GUID::zeroed()
            } else {
                *riid
            }
        };
        if guid == GUID::zeroed() && iid == ITfFnSearchCandidateProvider::IID {
            crate::alog!("provider: GetFunction -> search provider");
            let provider = crate::search_provider::SearchCandidateProvider::interface(
                crate::settings::bundled_database_path(),
            );
            return provider.cast();
        }
        // #181: hosts that only probe the alternates IID (MS documents
        // ITfFnGetLinguisticAlternates as the EITHER/OR alternative to the
        // search provider above — we answer both; this branch is new and the
        // search branch is byte-identical). Stateless provider over the
        // bundled DB; the requested range's text is the query.
        if guid == GUID::zeroed() && iid == ITfFnGetLinguisticAlternates::IID {
            crate::alog!("provider: GetFunction -> linguistic alternates");
            let provider = crate::linguistic_alternates::LinguisticAlternatesProvider::interface(
                self.client_id.get(),
                crate::settings::bundled_database_path(),
            );
            return provider.cast();
        }
        if guid == GUID::zeroed() && iid == ITfFnShowHelp::IID {
            crate::alog!("provider: GetFunction -> show help");
            let help = crate::search_provider::ShowHelp {};
            let iface: ITfFnShowHelp = help.into_object().to_interface();
            return iface.cast();
        }
        if guid == GUID::zeroed() && iid == ITfFnConfigure::IID {
            // #174: hosts' "Options…" menus — same provider surface, the
            // settings app instead of help.
            crate::alog!("provider: GetFunction -> configure");
            let configure = crate::search_provider::FnConfigure;
            let iface: ITfFnConfigure = configure.into_object().to_interface();
            return iface.cast();
        }
        if guid == GUID::zeroed() && iid == ITfFnReconversion::IID {
            crate::alog!("provider: GetFunction -> reconversion");
            let iface_ref: windows::core::InterfaceRef<'_, ITfTextInputProcessorEx> =
                self.as_interface_ref();
            let reconversion = crate::reconversion::Reconversion::interface(
                self as *const _,
                iface_ref.to_owned(),
            );
            return reconversion.cast();
        }
        crate::alog!("provider: GetFunction no match guid={guid:?} iid={iid:?}");
        Err(E_NOINTERFACE.into())
    }
}

impl ITfFunction_Impl for TextService_Impl {
    fn GetDisplayName(&self) -> Result<windows::core::BSTR> {
        Ok(windows::core::BSTR::from("Avro Keyboard"))
    }
}

/// Advise the openclose sink, THEN force the compartment open, and decide the
/// mirror state to adopt: the forced `open` counts only when the write
/// succeeded. After a FAILED write the initial state is kept, so `eat_key`
/// keeps failing OPEN (plain Latin passthrough) instead of eating keys while
/// the host still reports the compartment closed.
fn advise_then_force_open(
    advise: impl FnOnce(),
    force: impl FnOnce() -> bool,
    initial_open: bool,
) -> bool {
    advise();
    if force() {
        true
    } else {
        initial_open
    }
}

/// Pure verdict of one OPENCLOSE write: is the requested value in force?
/// A read-back that disagrees with `want` wins over a successful SetValue
/// (a compartment can accept the call and keep its value); an unreadable
/// read-back falls back to the write's own HRESULT. `written=false` with
/// `readback=Some(want)` is still success: the value was already there.
fn openclose_took(written: bool, readback: Option<bool>, want: bool) -> bool {
    match readback {
        Some(got) => got == want,
        None => written,
    }
}

/// VT_I4 extraction for compartment values (VT_EMPTY = unset -> None).
fn variant_i32(v: &windows::Win32::System::Variant::VARIANT) -> Option<i32> {
    use windows::Win32::System::Variant::{VARENUM, VT_I4};
    // SAFETY: VARIANT union read — the vt tag is checked (VT_EMPTY/VT_I4) before touching the tagged member.
    unsafe {
        if v.Anonymous.Anonymous.vt == VARENUM(0xFFFF) {
            return None; // VT_EMPTY
        }
        if v.Anonymous.Anonymous.vt == VT_I4 {
            return Some(v.Anonymous.Anonymous.Anonymous.lVal);
        }
        None
    }
}

/// Human-readable `ITfThreadMgrEx::GetActiveFlags` — the MS branch point
/// that names the host class (rich / console / XAML-UILess / secure /
/// comless). Unknown bits are never dropped.
fn describe_thread_flags(flags: u32) -> String {
    const TABLE: &[(u32, &str)] = &[
        (TF_TMF_ACTIVATED, "ACTIVATED"),
        (TF_TMF_COMLESS, "COMLESS"),
        (TF_TMF_CONSOLE, "CONSOLE"),
        (TF_TMF_IMMERSIVEMODE, "IMMERSIVE"),
        (TF_TMF_NOACTIVATETIP, "NOACTIVATETIP"),
        (TF_TMF_SECUREMODE, "SECURE"),
        (TF_TMF_UIELEMENTENABLEDONLY, "UIELEMENTONLY"),
        (TF_TMF_WOW16, "WOW16"),
    ];
    let mut names: Vec<&str> = TABLE
        .iter()
        .filter(|(bit, _)| flags & bit != 0)
        .map(|(_, name)| *name)
        .collect();
    let known: u32 = TABLE.iter().map(|(bit, _)| bit).fold(0, |a, b| a | b);
    let unknown = flags & !known;
    if unknown != 0 {
        names.push("UNKNOWN");
    }
    if names.is_empty() {
        return "none".to_string();
    }
    if unknown != 0 {
        format!("{} (unknown bits 0x{unknown:08X})", names.join("|"))
    } else {
        names.join("|")
    }
}

#[implement(
    ITfTextInputProcessorEx,
    ITfThreadMgrEventSink,
    ITfThreadFocusSink,
    ITfKeyEventSink,
    ITfTextEditSink,
    ITfTextLayoutSink,
    ITfDisplayAttributeProvider,
    ITfCompartmentEventSink,
    ITfFunctionProvider,
    ITfFunction,
    IAvroVersion
)]
pub struct TextService {
    /// Phonetic engine; fed by `ITfKeyEventSink::OnKeyDown` (interior-mutable
    /// because COM hands us `&self`).
    pub engine: RefCell<Engine>,
    /// Bounded roman-source history for `ITfFnReconversion` (#176). The newest
    /// entry is the last committed word; `pub(crate)` so the reconversion
    /// object can read it via its pinned service pointer.
    pub(crate) reconversion_ring: RefCell<VecDeque<CommitSource>>,
    /// Last session-active-gate answer, to log transitions only (see
    /// `eat_key`).
    was_session_us: Cell<bool>,
    /// Activation epoch: bumped at Activate AND Deactivate. A queued
    /// (TF_ES_ASYNC) edit session captures it when requested and drops
    /// itself if it is granted after the epoch moved — the engine reset and
    /// the context it was built against belong to an activation that ended.
    activation_epoch: Cell<u64>,
    /// Thread manager passed to `Activate`, kept for `Deactivate`.
    thread_mgr: RefCell<Option<ITfThreadMgr>>,
    /// `TfClientId` from `Activate` — used for edit sessions + key-sink (un)advise.
    client_id: Cell<u32>,
    /// Sink cookies for the thread-manager/focus event sinks.
    sink_cookies: RefCell<Vec<u32>>,
    key_sink_advised: Cell<bool>,
    /// Last seen `SettingsVersion` (bumped by the config app after a save).
    /// A difference from the registry value on keystroke = reload.
    settings_ver: Cell<u32>,
    /// Global preedit presentation. Default false = shaped Bengali inline;
    /// true = raw phonetic Latin in every host until commit.
    latin_preedit: Cell<bool>,
    /// The open word's composition (`Some` from the first key of a word until
    /// commit/cancel/host-termination). Sessions rewrite its range per key.
    composition: RefCell<Option<ITfComposition>>,
    /// Lazily created, kept for the service lifetime: TSF holds its own ref
    /// while a composition exists; ours keeps the object alive between words.
    composition_sink: RefCell<Option<ITfCompositionSink>>,
    /// The candidate window (T5 step 3); created on Activate (host UI
    /// thread), hidden on Deactivate.
    candidate_window: RefCell<Option<crate::candidate_window::CandidateWindow>>,
    /// #133 Ruling C: the floating mode pill, alive across
    /// Activate/Deactivate; created/destroyed per the TouchModePill
    /// setting + Bangla-profile activation (visible whenever active on a
    /// Bangla profile, not only mid-composition).
    mode_pill: RefCell<Option<crate::candidate_window::ModePill>>,
    /// The popup owner last written to the log by `popup_owner` (as the raw
    /// HWND value; 0 = null). The owner is resolved per keystroke while the
    /// strip shows, so only a CHANGE of the chosen owner gets a line.
    popup_owner_last: Cell<Option<isize>>,
    /// The last ITfContext a session was requested on — the click handler
    /// and focus-loss commit need a context to finalize through.
    last_ctx: RefCell<Option<ITfContext>>,
    /// TSF caret line box (screen x, top, bottom) captured in the last edit
    /// session; `None` when GetTextExt couldn't tell us.
    caret_anchor: RefCell<Option<(i32, i32, i32)>>,
    /// weasel `_fTestKeyDownPending`: set when OnTestKeyDown fully processed
    /// (and ate) a key, so the matching OnKeyDown (hosts that deliver both)
    /// doesn't process it twice. Stores the pending VK instead of a bare
    /// bool: if a DIFFERENT VK arrives before the matching OnKeyDown (some
    /// hosts skip OnKeyDown for eaten keys entirely), the stale entry would
    /// swallow that new key indefinitely — a VK mismatch invalidates it.
    /// 0 = nothing pending (VK 0 is never a real keystroke VK).
    test_key_down_pending: Cell<u32>,
    /// When the pending entry was recorded. The dedup expires after
    /// `TEST_KEY_DEDUP_WINDOW` (see `test_key_duplicate`): a host that never
    /// delivers the matching key-up or OnKeyDown cannot swallow a genuinely
    /// repeated key forever.
    test_key_down_at: Cell<Option<std::time::Instant>>,
    /// Word-active edge tracker: the candidate view resets to page 0 when a
    /// NEW word starts (empty->composing transition).
    word_active: Cell<bool>,
    /// Wall-clock start of the in-flight keystroke, stamped at `process_key`
    /// entry and logged at the end of `DoEditSession` — the whole-DLL
    /// keystroke cost (engine + SetText + GetTextExt + paint).
    pub(crate) keystroke_t0: Cell<Option<std::time::Instant>>,
    /// UILess (search box): the UI-element manager, cast from the thread
    /// manager at Activate.
    ui_mgr: RefCell<Option<ITfUIElementMgr>>,
    /// Category manager (cached at Activate): mints the TfGuidAtom for
    /// `GUID_PROP_ATTRIBUTE` so hosts style the preedit from our display
    /// attribute provider at composition time.
    category_mgr: RefCell<Option<ITfCategoryMgr>>,
    /// Input-mode compartment: the thread-wide
    /// `GUID_COMPARTMENT_KEYBOARD_OPENCLOSE`. Kept alive so Deactivate can
    /// unadvise our sink. A host (or shell UI) setting this to 0 closes the
    /// IME: keys pass through untouched, word finalized.
    openclose: RefCell<Option<ITfCompartment>>,
    openclose_cookie: Cell<u32>,
    /// Current OPENCLOSE answer (fail-open: unset compartment = open).
    compartment_open: Cell<bool>,
    /// The thread-wide `GUID_COMPARTMENT_KEYBOARD_DISABLED` compartment —
    /// kept alive so Deactivate can unadvise our sink. Advised at Activate
    /// so a runtime flip reaches us mid-session (#133 fix 4).
    kb_disabled: RefCell<Option<ITfCompartment>>,
    kb_disabled_cookie: Cell<u32>,
    /// Current KEYBOARD_DISABLED answer (false = normal). A runtime flip to
    /// nonzero ends the in-flight word and suppresses keys until re-enabled
    /// (#133 fix 4; no notify toast — the host owns the messaging).
    keyboard_disabled: Cell<bool>,
    /// Last per-thread composed mode this process published (see
    /// `sync_composed_mode`) - a change check, not state.
    last_composed: Cell<Option<bool>>,
    /// Live touch-keyboard screen rect (`IFrameworkInputPane`
    /// Showing/Hiding), consulted by candidate placement. None = hidden /
    /// no touch hardware.
    tkb_rect: RefCell<Option<RECT>>,
    /// Assistive-tech pending selection: UIA `SelectionItem::Select` arrives
    /// on client threads with no TSF context, so it records the wish here;
    /// process_key drains it on the next Enter/Space commit and any other
    /// in-app keystroke clears it. usize::MAX = none.
    uia_pending_select: std::sync::atomic::AtomicUsize,
    /// Language-bar mode button (GUID_LBI_INPUTMODE), alive across
    /// Activate/Deactivate. Icon + tooltip track the OPENCLOSE compartment;
    /// left-click toggles it.
    langbar_button: RefCell<Option<crate::lang_bar::LangBarButtonHandle>>,
    /// The host-rendered candidate element, while UILess is active.
    uielement: RefCell<Option<crate::ui_element::CandidateUIElementHandle>>,
    /// Active UILess element id (valid while `uiless_active`).
    uielement_id: Cell<u32>,
    /// The host answered BeginUIElement with pbShow=TRUE — it draws the
    /// candidates; our own window must stay hidden.
    uiless_active: Cell<bool>,
    /// The host actually called `SetIntegrationStyle` on the active element
    /// — it PROMISED to drive selection via the element's OnKeyDown. Only
    /// then does the key sink yield Up/Down/Enter/Esc (a host that begins
    /// the element without integrating would leave those keys ownerless).
    integrated_style: Cell<bool>,
    /// The focused document (set by OnSetFocus) — the UILess element's
    /// GetDocumentMgr answer.
    last_dim: RefCell<Option<ITfDocumentMgr>>,
    /// #24: the focused context exposes an editable text range (probed on
    /// document focus changes via `edit_session::context_is_editable`).
    /// The mode pill's text-input gate — TSF activates on ANY hwnd focus,
    /// so foreground ownership alone is not enough to show it.
    pill_editable_context: Cell<bool>,
    /// The context the #24 gate was last probed against. Context push/pop
    /// re-probes skip when the focused context is unchanged, so the sync
    /// edit session stays a focus-transition cost only.
    pill_probed_ctx: RefCell<Option<ITfContext>>,
    /// Text-edit sink context + cookie (weasel `_InitTextEditSink`): advised
    /// on the focused document's top context; OnEndEdit closes the word when
    /// the caret moves out of the composition range (otherwise the candidate
    /// window lingers with dead state — arrows and ESC dead).
    text_edit_sink_ctx: RefCell<Option<ITfContext>>,
    text_edit_sink_cookie: Cell<u32>,
    /// Text-layout sink context + cookie: advised on the focused document's
    /// top context alongside the text-edit sink. OnLayoutChange re-anchors the
    /// candidate window when the host reflows text (scroll/resize), so the
    /// strip follows the caret without waiting for the next keystroke.
    text_layout_sink_ctx: RefCell<Option<ITfContext>>,
    text_layout_sink_cookie: Cell<u32>,
}

impl TextService {
    pub fn new() -> Self {
        Self::with_autocorrect(crate::settings::load_autocorrect_dict())
    }

    /// Build the service with an explicit autocorrect dictionary. `new` loads
    /// the real (bundled + user) dict; tests inject an empty one so they
    /// never depend on the developer's actual user.dict.
    pub fn with_autocorrect(dict: avro_keyboard_parser::Autocorrect) -> Self {
        // Debug logging is opt-in (release gate #66): `DebugLogging=YES`.
        crate::log::set_enabled(crate::settings::debug_logging());
        let mut engine = Engine::new(crate::settings::load_engine_options());
        engine.with_autocorrect(dict);
        // Remembered manual candidate choices (CandidateOptions.dat).
        engine.with_candidate_dict(crate::settings::load_candidate_dict());
        // Attach the bundled word database when findable (installed or dev
        // layout). PhoneticMode still gates use — Char/OnlyChar typing is
        // unchanged; DICT selects dictionary-first.
        if let Some(path) = crate::settings::bundled_database_path() {
            let t0 = std::time::Instant::now();
            match avro_keyboard_parser::WordDb::open(&path) {
                Some(db) => {
                    engine.attach_db(db);
                    crate::alog!(
                        "word db attached: {:?} (open+suffix load {:?})",
                        path,
                        t0.elapsed()
                    );
                }
                None => crate::alog!("word db open FAILED: {:?}", path),
            }
        } else {
            crate::alog!(
                "word db not found near {:?} (installed or dev layout); dictionary candidates inactive",
                crate::settings::dll_dir_for_log()
            );
        }
        // Attach the LM pack when a valid one is found (see `validate_lm_pack`).
        // The SmartRank OPTION gates use per keystroke, so installing the pack
        // is enough to make the config toggle work; a lite pack loads
        // unigram-only.
        if let Some(dir) = crate::settings::bundled_lm_dir() {
            let variant = crate::settings::validate_lm_pack(&dir).unwrap_or_else(|| "?".into());
            match avro_keyboard_parser::FstLm::open(&dir) {
                Some(lm) => {
                    engine.attach_lm(std::sync::Arc::new(lm));
                    crate::alog!("lm attached: {:?} variant={}", dir, variant);
                }
                None => crate::alog!("lm blobs unreadable: {:?}", dir),
            }
        }
        // COM server lock: this object registers MSCTF sinks and owns a
        // window class — the DLL must stay resident until the LAST service
        // is released (see com.rs G_OBJECTS).
        crate::com::G_OBJECTS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Self {
            engine: RefCell::new(engine),
            reconversion_ring: RefCell::new(VecDeque::new()),
            was_session_us: Cell::new(true),
            activation_epoch: Cell::new(0),
            // Baseline for the settings-version poll: don't reload for a
            // change that predates this TIP's activation.
            settings_ver: Cell::new(crate::settings::settings_version()),
            latin_preedit: Cell::new(crate::settings::load_latin_preedit()),
            thread_mgr: RefCell::new(None),
            client_id: Cell::new(0),
            sink_cookies: RefCell::new(Vec::new()),
            key_sink_advised: Cell::new(false),
            composition: RefCell::new(None),
            composition_sink: RefCell::new(None),
            candidate_window: RefCell::new(None),
            mode_pill: RefCell::new(None),
            popup_owner_last: Cell::new(None),
            last_ctx: RefCell::new(None),
            caret_anchor: RefCell::new(None),
            test_key_down_pending: Cell::new(0),
            test_key_down_at: Cell::new(None),
            word_active: Cell::new(false),
            keystroke_t0: Cell::new(None),
            ui_mgr: RefCell::new(None),
            category_mgr: RefCell::new(None),
            openclose: RefCell::new(None),
            openclose_cookie: Cell::new(0),
            compartment_open: Cell::new(true),
            kb_disabled: RefCell::new(None),
            kb_disabled_cookie: Cell::new(0),
            keyboard_disabled: Cell::new(false),
            last_composed: Cell::new(None),
            tkb_rect: RefCell::new(None),
            uia_pending_select: std::sync::atomic::AtomicUsize::new(usize::MAX),
            langbar_button: RefCell::new(None),
            uielement: RefCell::new(None),
            uielement_id: Cell::new(0),
            uiless_active: Cell::new(false),
            integrated_style: Cell::new(false),
            last_dim: RefCell::new(None),
            pill_editable_context: Cell::new(false),
            pill_probed_ctx: RefCell::new(None),
            text_edit_sink_ctx: RefCell::new(None),
            text_edit_sink_cookie: Cell::new(u32::MAX), // TF_INVALID_COOKIE
            text_layout_sink_ctx: RefCell::new(None),
            text_layout_sink_cookie: Cell::new(u32::MAX), // TF_INVALID_COOKIE
        }
    }

    /// The open composition, if any (cloned interface ref).
    pub(crate) fn composition(&self) -> Option<ITfComposition> {
        self.composition.borrow().clone()
    }

    /// Current activation epoch: queued edit sessions capture it at request
    /// time and validate themselves against it when the host grants them
    /// (see `EditSession::DoEditSession`).
    pub(crate) fn activation_epoch(&self) -> u64 {
        self.activation_epoch.get()
    }

    pub(crate) fn set_composition(&self, comp: ITfComposition) {
        *self.composition.borrow_mut() = Some(comp);
    }

    /// Take the open composition (ownership transfer — see the commit path).
    pub(crate) fn take_composition(&self) -> Option<ITfComposition> {
        self.composition.borrow_mut().take()
    }

    pub(crate) fn is_composing(&self) -> bool {
        // Source of truth is the engine buffer, NOT the (possibly async)
        // composition state. This keeps the eat-key / commit decision correct
        // even before an edit session has run.
        !self.engine.borrow().buffer().is_empty()
    }

    /// Global Latin compatibility mode, or an explicit advanced host override.
    pub(crate) fn latin_preedit(&self) -> bool {
        self.latin_preedit.get() || latin_preedit_host_override()
    }

    /// Caption row for the candidate strip at the real call site (#163):
    /// derived from the LIVE setting and engine state, not built inline, so a
    /// test can pin the wiring without a candidate window or a TSF host.
    fn caption(&self, predicting: bool) -> Option<String> {
        let engine = self.engine.borrow();
        latin_caption(CaptionInput {
            predicting,
            latin_preedit: self.latin_preedit(),
            buffer: engine.buffer(),
            candidates: engine.last_candidates(),
        })
        .map(str::to_string)
    }

    /// Capture the single commit choke point's engine state BEFORE
    /// `engine.commit()` clears the buffer (#176). Source, options and the
    /// final Bangla output are read under two borrows — the buffer text and
    /// the committed output — so a later candidate selection cannot split the
    /// entry. `None` for swallowed keys (no source).
    pub(crate) fn capture_commit_source(&self) -> Option<CommitSource> {
        let (source, options, candidates) = {
            let engine = self.engine.borrow();
            let source = engine.buffer().to_string();
            if source.is_empty() {
                return None;
            }
            (
                source,
                engine.options.clone(),
                bounded_candidates(engine.last_candidates()),
            )
        };
        let output = self.final_output().unwrap_or_default();
        Some(CommitSource {
            source,
            options,
            output,
            candidates,
        })
    }

    /// Record a captured committed word in the bounded ring (#176). Append-only
    /// — normal commit semantics are untouched.
    pub(crate) fn record_commit_source(&self, entry: CommitSource) {
        let mut ring = self.reconversion_ring.borrow_mut();
        if ring.len() == MAX_RECONVERSION_HISTORY {
            ring.pop_front();
        }
        ring.push_back(entry);
    }

    /// Last focused document context (reconversion fallback when the passed
    /// range has no context). Returns a clone so no borrow spans a COM call.
    pub(crate) fn last_context(&self) -> Option<ITfContext> {
        self.last_ctx.borrow().clone()
    }

    /// The word's final Bangla output at commit time: the currently selected
    /// candidate (the engine's live output == `last_candidates[selected]`).
    /// `None` when the engine has no candidates (swallowed keys only).
    pub(crate) fn final_output(&self) -> Option<String> {
        let engine = self.engine.borrow();
        engine
            .selected_index()
            .and_then(|i| engine.last_candidates().get(i).cloned())
            .filter(|t| !t.is_empty())
    }
}

impl Drop for TextService {
    fn drop(&mut self) {
        // Pair with the constructor's G_OBJECTS increment (com.rs): the DLL
        // becomes unloadable only when no service instance remains —
        // unloading earlier dangled MSCTF sink callbacks into freed code.
        crate::com::G_OBJECTS.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}

impl ITfTextInputProcessor_Impl for TextService_Impl {
    fn Activate(&self, ptim: Ref<ITfThreadMgr>, tid: u32) -> Result<()> {
        let thread_mgr = ptim.ok()?;
        // A new activation invalidates every edit session queued by a
        // previous one (see `EditSession::DoEditSession`).
        self.activation_epoch.set(self.activation_epoch.get() + 1);
        self.client_id.set(tid);
        // Re-read settings on activation so config changes apply live (the
        // engine re-parses the whole buffer each keystroke, so an option flip
        // re-renders consistently on the next key).
        self.engine.borrow_mut().options = crate::settings::load_engine_options();
        self.latin_preedit
            .set(crate::settings::load_latin_preedit());

        // Create the candidate window on this (host UI) thread — the host
        // message pump drives our wndproc. A new activation re-creates the
        // window, so the owner log cache restarts with it.
        self.popup_owner_last.set(None);
        let candidate_window = crate::candidate_window::CandidateWindow::create(
            std::ptr::from_ref(self),
            self.popup_owner(),
        );
        if candidate_window.is_some() {
            crate::alog!("candidate window created");
        } else {
            crate::alog!("candidate window: not created (CreateWindowExW failed)");
        }
        *self.candidate_window.borrow_mut() = candidate_window;

        // SAFETY: ITfThreadMgrEx::GetActiveFlags on a successfully cast live interface; best-effort, silence on failure.
        unsafe {
            // Name the host class once per activation — the MS
            // `GetActiveFlags` branch point (rich / console / XAML-UILess /
            // secure / comless). Best-effort; silence on failure.
            if let Ok(tmex) = thread_mgr.cast::<ITfThreadMgrEx>() {
                if let Ok(flags) = tmex.GetActiveFlags() {
                    crate::alog!(
                        "hostclass: [{}] flags=0x{flags:08X} ({})",
                        host_exe_for_log(),
                        describe_thread_flags(flags)
                    );
                }
            }
            let source: ITfSource = thread_mgr.cast()?;
            let mut cookies = self.sink_cookies.borrow_mut();
            cookies.push(source.AdviseSink(&ITfThreadMgrEventSink::IID, self.as_interface_ref())?);
            cookies.push(source.AdviseSink(&ITfThreadFocusSink::IID, self.as_interface_ref())?);

            // Advise the key-event sink so we receive keystrokes while in
            // the foreground (delivery limited to keystroke focus).
            let keystroke_mgr: ITfKeystrokeMgr = thread_mgr.cast()?;
            keystroke_mgr.AdviseKeyEventSink(tid, self.as_interface_ref(), true)?;
            self.key_sink_advised.set(true);

            *self.ui_mgr.borrow_mut() = thread_mgr.cast::<ITfUIElementMgr>().ok();
            // Display attributes (preedit styling): the category manager
            // mints the TfGuidAtom for GUID_PROP_ATTRIBUTE at composition
            // time (see `apply_display_attribute`).
            let catmgr = {
                use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
                CoCreateInstance(&CLSID_TF_CategoryMgr, None, CLSCTX_INPROC_SERVER).ok()
            };
            *self.category_mgr.borrow_mut() = catmgr;

            // Expose the function provider on this thread (SampleIME
            // `_InitFunctionProviderSink` = AdviseSingleSink); unadvised in
            // Deactivate. Failure is non-fatal — typing must not depend on it.
            if let Ok(source_single) = thread_mgr.cast::<ITfSourceSingle>() {
                let iface: windows::core::InterfaceRef<'_, ITfTextInputProcessorEx> =
                    self.as_interface_ref();
                let strong: Option<windows::core::IUnknown> = iface.to_owned().cast().ok();
                match strong {
                    Some(strong) => {
                        if let Err(e) =
                            source_single.AdviseSingleSink(tid, &ITfFunctionProvider::IID, &strong)
                        {
                            crate::alog!("provider: AdviseSingleSink FAILED hr={e:?}");
                        } else {
                            crate::alog!("provider: function provider advised");
                        }
                    }
                    None => crate::alog!("provider: self-cast to IUnknown failed"),
                }
            }

            // Input-mode compartment: honor the thread-wide OPENCLOSE —
            // advise a sink so a host (or shell UI) can close us, and
            // announce open on activation (a selected converting IME is
            // open; matches Japanese IME behavior).
            if let Ok(comp_mgr) = thread_mgr.cast::<ITfCompartmentMgr>() {
                // KEYBOARD_DISABLED: a nonzero value means the host wants no
                // keyboard at all (password/secure surfaces). Honor it from
                // the first keystroke AND advise the sink so a runtime flip
                // ends the word + suppresses keys until re-enabled (#133
                // fix 4; unset = normal, fail-open).
                if let Ok(dis) = comp_mgr.GetCompartment(&GUID_COMPARTMENT_KEYBOARD_DISABLED) {
                    let v = dis.GetValue().ok().as_ref().and_then(variant_i32);
                    self.keyboard_disabled.set(v.unwrap_or(0) != 0);
                    if let Ok(source) = dis.cast::<ITfSource>() {
                        if let Ok(cookie) = source
                            .AdviseSink(&ITfCompartmentEventSink::IID, self.as_interface_ref())
                        {
                            *self.kb_disabled.borrow_mut() = Some(dis);
                            self.kb_disabled_cookie.set(cookie);
                        }
                    }
                    crate::alog!(
                        "keyboard disabled compartment: advised (initial {})",
                        self.keyboard_disabled.get()
                    );
                }
                if let Ok(comp) = comp_mgr.GetCompartment(&GUID_COMPARTMENT_KEYBOARD_OPENCLOSE) {
                    self.compartment_open.set(
                        comp.GetValue()
                            .map(|v| variant_i32(&v) != Some(0))
                            .unwrap_or(true),
                    );
                    let initial_open = self.compartment_open.get();
                    // Advise BEFORE forcing the compartment open: the sink
                    // must see the very change we make next. A sink advised
                    // after SetValue misses that event, the in-memory mirror
                    // keeps the initial `closed`, and eat_key then fails
                    // OPEN for the whole life of the process (no key is
                    // ever eaten, the IME silently types Latin).
                    //
                    // The force result decides the mirror: adopting `open`
                    // after a FAILED write would eat keys while the host
                    // still reports the compartment closed (worse than the
                    // Latin passthrough a kept `closed` mirror gives).
                    let forced_open = advise_then_force_open(
                        || {
                            if let Ok(source) = comp.cast::<ITfSource>() {
                                if let Ok(cookie) = source.AdviseSink(
                                    &ITfCompartmentEventSink::IID,
                                    self.as_interface_ref(),
                                ) {
                                    *self.openclose.borrow_mut() = Some(comp.clone());
                                    self.openclose_cookie.set(cookie);
                                }
                            }
                        },
                        || {
                            comp.SetValue(0, &windows::Win32::System::Variant::VARIANT::from(1i32))
                                .is_ok()
                        },
                        initial_open,
                    );
                    self.compartment_open.set(forced_open);
                    // Tray-mode mirror: publish ONCE, after the force, so the
                    // badge cannot flicker closed->open on every activation.
                    crate::settings::publish_mode_open(forced_open);
                    self.sync_composed_mode();
                    if !forced_open {
                        crate::alog!("openclose: force-open failed, mirror stays closed");
                    }
                    crate::alog!(
                        "openclose: advised (initial {})",
                        if initial_open { "open" } else { "closed" }
                    );
                }
            }

            // #133 Ruling C (option 1): the floating mode pill — visible
            // whenever the TIP is active on a Bangla profile (TouchModePill
            // = NO opts out). Created on this thread like the candidate
            // window; AFTER the compartment block so the pill reflects the
            // announced initial open state.
            self.refresh_mode_pill();

            // Language-bar mode button — OPT-IN (default OFF): on Win11 the
            // SHOWNINTRAY item renders as a second tray icon and the config
            // exe's tray badge supersedes it. Removal paired in Deactivate.
            if crate::settings::load_langbar_item_enabled() {
                if let Ok(bar_mgr) = thread_mgr.cast::<ITfLangBarItemMgr>() {
                    let iface: windows::core::InterfaceRef<'_, ITfTextInputProcessorEx> =
                        self.as_interface_ref();
                    let strong: Option<windows::core::IUnknown> = iface.to_owned().cast().ok();
                    if let Some(strong) = strong {
                        let button = crate::lang_bar::LangBarButton::new(self as *const _, strong);
                        let handle = crate::lang_bar::LangBarButtonHandle::new(button);
                        if bar_mgr.AddItem(&handle.item()).is_ok() {
                            *self.langbar_button.borrow_mut() = Some(handle);
                            crate::alog!("langbar: button added");
                        }
                    }
                }
            }
        }
        self.thread_mgr.replace(Some(thread_mgr.clone()));
        // The DLL is the only exact source of its own activation — announce
        // it to the badge host (best-effort; see crates/tsf/src/badge.rs).
        // The Win32 thread id, NOT the TfClientId `tid` parameter (different
        // id spaces — the badge matches against foreground thread ids).
        // SAFETY: pointerless Win32 thread/state query; nothing to violate.
        crate::badge::tip_activated(unsafe {
            windows::Win32::System::Threading::GetCurrentThreadId()
        });
        Ok(())
    }

    fn Deactivate(&self) -> Result<()> {
        // Any session still queued from this activation is stale the moment
        // it ends: bump the epoch BEFORE the engine reset so a late grant
        // (keep_alive keeps us alive) cannot mutate post-Deactivate state.
        self.activation_epoch.set(self.activation_epoch.get() + 1);
        // SAFETY: pointerless Win32 thread/state query; nothing to violate.
        crate::badge::tip_deactivated(unsafe {
            windows::Win32::System::Threading::GetCurrentThreadId()
        });
        // This thread no longer hosts us - its published composed mode would
        // be stale from this moment (the host trusts it while the announce
        // says we are alive here).
        // SAFETY: pointerless Win32 thread/state query; nothing to violate.
        let tid = unsafe { windows::Win32::System::Threading::GetCurrentThreadId() };
        crate::settings::clear_composed_mode(tid);
        self.last_composed.set(None);
        let thread_mgr = self.thread_mgr.take();
        let cookies = self.sink_cookies.take();
        self.engine.borrow_mut().reset();
        // End any active UILess element BEFORE dropping the interfaces.
        self.end_uiless_element();
        *self.ui_mgr.borrow_mut() = None;
        if let Some(tm) = thread_mgr.as_ref() {
            if let Ok(source_single) = tm.cast::<ITfSourceSingle>() {
                // SAFETY: unadvise/remove with the cookie or handle returned by the matching Advise/Add earlier in this object's lifetime.
                let _ = unsafe {
                    source_single
                        .UnadviseSingleSink(self.client_id.get(), &ITfFunctionProvider::IID)
                };
                crate::alog!("provider: function provider unadvised");
            }
        }
        *self.category_mgr.borrow_mut() = None;
        // Unadvise the OPENCLOSE sink (advised on the compartment's own
        // ITfSource, not the thread manager) and reset to fail-open.
        if let Some(comp) = self.openclose.borrow_mut().take() {
            if let Ok(source) = comp.cast::<ITfSource>() {
                // SAFETY: unadvise/remove with the cookie or handle returned by the matching Advise/Add earlier in this object's lifetime.
                let _ = unsafe { source.UnadviseSink(self.openclose_cookie.get()) };
            }
        }
        self.openclose_cookie.set(0);
        self.compartment_open.set(true);
        // Unadvise the DISABLED compartment sink the same way; reset to the
        // fail-open normal answer for the next activation (#133 fix 4).
        if let Some(comp) = self.kb_disabled.borrow_mut().take() {
            if let Ok(source) = comp.cast::<ITfSource>() {
                // SAFETY: unadvise/remove with the cookie or handle returned by the matching Advise/Add earlier in this object's lifetime.
                let _ = unsafe { source.UnadviseSink(self.kb_disabled_cookie.get()) };
            }
        }
        self.kb_disabled_cookie.set(0);
        self.keyboard_disabled.set(false);
        // Unadvise the layout sink from the focused context (best-effort,
        // idempotent) — the advise happens in thread-mgr OnSetFocus.
        self.unadvise_text_layout_sink();
        // #197: same for the text-edit sink (advised on the same top context
        // by init_text_edit_sink) — releasing only the layout sink left it
        // advised on a context that can outlive the activation.
        self.unadvise_text_edit_sink();
        if let Some(handle) = self.langbar_button.borrow_mut().take() {
            if let Some(bar_mgr) = thread_mgr
                .as_ref()
                .and_then(|tm| tm.cast::<ITfLangBarItemMgr>().ok())
            {
                // SAFETY: unadvise/remove with the cookie or handle returned by the matching Advise/Add earlier in this object's lifetime.
                let _ = unsafe { bar_mgr.RemoveItem(&handle.item()) };
            }
            crate::alog!("langbar: button removed");
        }
        *self.last_dim.borrow_mut() = None;
        // No focused document any more: close the pill's text-input gate
        // and release the remembered probe context.
        self.pill_editable_context.set(false);
        *self.pill_probed_ctx.borrow_mut() = None;
        // Tear the mode pill down on this thread (created at Activate like
        // the candidate window; #133 Ruling C).
        if let Some(pill) = self.mode_pill.borrow_mut().take() {
            pill.destroy();
            crate::alog!("mode pill: destroyed");
        }
        // Tear the candidate window down on this thread (it was created
        // here; its wndproc ran on this thread's pump).
        if let Some(window) = self.candidate_window.borrow_mut().take() {
            window.destroy();
            crate::alog!("candidate window destroyed");
        }
        // Deactivate drops everything — clear the Predicting state too.
        self.engine.borrow_mut().leave_predicting();
        // Drop the click-handler's context reference — holding it across
        // Deactivate keeps a closed document's context alive.
        *self.last_ctx.borrow_mut() = None;
        // Drop the composition reference without ending it: if a composition
        // is still open the host terminates it (OnCompositionTerminated
        // resyncs the engine; with the cell already empty it no-ops).
        self.composition.borrow_mut().take();
        self.composition_sink.borrow_mut().take();
        // Deactivate drops the whole key state — a stale pending entry here
        // would swallow the first key after reactivation.
        self.test_key_down_pending.set(0);
        self.test_key_down_at.set(None);
        if let Some(thread_mgr) = thread_mgr {
            // SAFETY: unadvise/remove with the cookie or handle returned by the matching Advise/Add earlier in this object's lifetime.
            unsafe {
                if self.key_sink_advised.replace(false) {
                    // Best-effort: a failure here must not strand the sinks
                    // unadvised below (early return leaked them until 2026-11).
                    match thread_mgr.cast::<ITfKeystrokeMgr>() {
                        Ok(keystroke_mgr) => {
                            if let Err(err) =
                                keystroke_mgr.UnadviseKeyEventSink(self.client_id.get())
                            {
                                crate::alog!("deactivate: UnadviseKeyEventSink failed: {err}");
                            }
                        }
                        Err(err) => {
                            crate::alog!("deactivate: keystroke-mgr cast failed: {err}");
                        }
                    }
                }
                match thread_mgr.cast::<ITfSource>() {
                    Ok(source) => {
                        for cookie in cookies {
                            if let Err(err) = source.UnadviseSink(cookie) {
                                crate::alog!("deactivate: UnadviseSink({cookie}) failed: {err}");
                            }
                        }
                    }
                    Err(err) => {
                        crate::alog!("deactivate: thread-mgr ITfSource cast failed: {err}");
                    }
                }
            }
        }
        Ok(())
    }
}

impl ITfTextInputProcessorEx_Impl for TextService_Impl {
    fn ActivateEx(&self, ptim: Ref<ITfThreadMgr>, tid: u32, _dwflags: u32) -> Result<()> {
        self.Activate(ptim, tid)
    }
}

impl ITfThreadMgrEventSink_Impl for TextService_Impl {
    fn OnInitDocumentMgr(&self, _pdim: Ref<ITfDocumentMgr>) -> Result<()> {
        Ok(())
    }
    fn OnUninitDocumentMgr(&self, _pdim: Ref<ITfDocumentMgr>) -> Result<()> {
        Ok(())
    }
    fn OnSetFocus(
        &self,
        pdimfocus: Ref<ITfDocumentMgr>,
        _pdimprevfocus: Ref<ITfDocumentMgr>,
    ) -> Result<()> {
        // The UILess element's GetDocumentMgr answer.
        let dim = pdimfocus.ok().ok().cloned();
        // weasel `_InitTextEditSink`: (re)advise the text-edit sink on the
        // newly focused document's top context.
        self.init_text_edit_sink(dim.as_ref());
        // Advise the layout sink on the same top context so host reflow
        // notifications keep the candidate strip anchored to the caret.
        self.advise_text_layout_sink(dim.as_ref());
        *self.last_dim.borrow_mut() = dim;
        // #24: TSF activates on ANY hwnd focus (image viewers included), so
        // foreground ownership alone is not a text-input signal. Probe the
        // newly focused document for an editable range and feed the mode
        // pill's visibility decision with it (a null document manager
        // clears it), then re-apply the pill rule.
        self.update_pill_editable_context();
        self.sync_mode_pill_visibility();
        Ok(())
    }
    fn OnPushContext(&self, pic: Ref<ITfContext>) -> Result<()> {
        // #24: focus can move between contexts inside one document without
        // another OnSetFocus. Re-probe against the pushed context (the new
        // top) so a stale "editable" never survives over a non-text
        // surface; the probe is skipped when it is the context already
        // probed (see probe_pill_editable_context). Pushes are ordered
        // AFTER the stack update (the context is already the top), so the
        // pushed context is a valid probe target inline.
        //
        // #36 LENS 4 finding 3: the same push changes the top the document
        // sinks (text-edit + layout) are advised on. Follow it exactly like
        // the OnSetFocus path, or caret-away commits and layout re-anchoring
        // stop firing in apps that push contexts. Clone the interface out of
        // the Ref first: every helper below scopes its RefCell borrows to a
        // single statement and never holds one across a COM call.
        let ctx = pic.ok().ok().cloned();
        self.init_text_edit_sink_ctx(ctx.as_ref());
        self.advise_text_layout_sink_ctx(ctx.as_ref());
        self.probe_pill_editable_context(ctx.as_ref(), false);
        self.sync_mode_pill_visibility();
        Ok(())
    }
    fn OnPopContext(&self, pic: Ref<ITfContext>) -> Result<()> {
        // MSDN does not document whether the pop has completed when this
        // callback fires, and the TSF manager calls the sink BEFORE the
        // stack update (the Wine/ReactOS document manager removes the
        // context after notifying sinks), so GetTop() here can still return
        // the context being popped. Never probe or cache that answer.
        let popped = pic.ok().ok();
        let dim = self.last_dim.borrow().clone();
        let ctx = dim.as_ref().and_then(|dim| {
            // SAFETY: read-only document-manager query on the interface stored at OnSetFocus; out is an owned interface ref.
            unsafe { dim.GetTop().ok() }
        });
        if ctx.as_ref().is_some_and(|top| {
            popped
                .as_ref()
                .is_some_and(|p| Self::same_com_object(top, p))
        }) {
            // Pop still pending: re-probe on the next message-loop turn of
            // our pill window (a wndproc-context edit session inside the pop
            // frame is the re-entry shape that panicked hosts - the
            // WM_APP_PILL_TOGGLE precedent). With no pill window there is
            // nothing to show: forget the cached answer AND close the gate,
            // or a pill created later by refresh_mode_pill would show from
            // the popped context's stale 'editable' until the next event.
            //
            // The document sinks cannot be re-advised either - the new top is
            // unknowable until the stack settles, and advising the popped
            // context is what we are trying to avoid. The next focus/push
            // event re-advises them; this branch is the Wine/ReactOS shape,
            // not the Windows one (where GetTop already answers the new top).
            if !self.post_deferred_pill_probe() {
                *self.pill_probed_ctx.borrow_mut() = None;
                self.pill_editable_context.set(false);
            }
            return Ok(());
        }
        // Pop completed: the new top owns the document sinks too (#36 LENS 4
        // finding 3) - same advise shape as OnSetFocus/OnPushContext.
        self.init_text_edit_sink_ctx(ctx.as_ref());
        self.advise_text_layout_sink_ctx(ctx.as_ref());
        self.probe_pill_editable_context(ctx.as_ref(), false);
        self.sync_mode_pill_visibility();
        Ok(())
    }
}

impl ITfThreadFocusSink_Impl for TextService_Impl {
    fn OnSetThreadFocus(&self) -> Result<()> {
        // #191 finding 3: OnKillThreadFocus unadvised the layout sink, but a
        // thread-focus cycle need not produce a thread-mgr OnSetFocus — the
        // next keystroke would otherwise re-anchor against a dead sink. Restore
        // from the remembered docmgr; a no-op after Deactivate cleared it.
        let dim = self.last_document_mgr();
        self.advise_text_layout_sink(dim.as_ref());
        Ok(())
    }
    fn OnKillThreadFocus(&self) -> Result<()> {
        // Unadvise the layout sink: no document is focused on this thread now;
        // re-advise on the next thread-mgr OnSetFocus.
        self.unadvise_text_layout_sink();
        // Same treatment as key-sink focus loss: never lose the word.
        self.finalize_word_on_focus_loss("thread focus lost");
        // Predictions are not committed text — focus loss dismisses them
        // even when no word was in flight.
        if self.engine.borrow().predicting() {
            self.dismiss_predictions();
        }
        Ok(())
    }
}

impl ITfTextLayoutSink_Impl for TextService_Impl {
    /// The host reflowed the document (scroll / resize / layout change):
    /// re-anchor the candidate strip to the composition's fresh extent so it
    /// keeps tracking the caret without a keystroke. Only `TF_LC_CHANGE` while
    /// a word is in flight matters; everything else is a no-op.
    fn OnLayoutChange(
        &self,
        pic: Ref<ITfContext>,
        lcode: TfLayoutCode,
        _pview: Ref<ITfContextView>,
    ) -> Result<()> {
        if !Self::layout_change_needs_reanchor(lcode, self.is_composing()) {
            return Ok(());
        }
        // A layout callback has no edit cookie: re-anchor through a read-only
        // edit session so GetTextExt gets a real document lock (the same
        // capture the keystroke path uses). No RefCell borrow is held across
        // the session request.
        if let Ok(ctx) = pic.ok() {
            self.reanchor_from_layout(ctx);
        }
        self.refresh_candidate_window();
        Ok(())
    }
}

impl ITfKeyEventSink_Impl for TextService_Impl {
    fn OnSetFocus(&self, fforeground: BOOL) -> Result<()> {
        if !fforeground.as_bool() {
            // Unadvise the layout sink: its callbacks belong to the focused
            // document; re-advise on the next thread-mgr OnSetFocus.
            self.unadvise_text_layout_sink();
            // weasel KeyEventSink.cpp:65-74 — focus loss aborts the in-flight
            // word. Avro semantics: keep the typed text (commit), never lose
            // the word on an alt-tab.
            self.finalize_word_on_focus_loss("key-sink focus lost");
            // Predictions dismiss on focus loss (never committed text).
            if self.engine.borrow().predicting() {
                self.dismiss_predictions();
            }
            // #133 S1: the pill is scoped to the focused thread — hide it
            // with the input context. A DIRECT hide, not a re-evaluation: a
            // same-process foreground must not resurrect it mid-loss. The
            // sync path (foreground hook / focus regain) re-shows it.
            // The right-click menu runs a modal loop on this thread and
            // owns the pill: hiding it would dismiss the menu. Same guard
            // as sync_mode_pill_visibility / the candidate-strip anchor
            // path; the menu's tail re-sync hides the pill once it closes.
            let pill = *self.mode_pill.borrow();
            if let Some(pill) = pill {
                if !crate::candidate_window::pill_menu_open() {
                    pill.hide();
                }
            }
        } else {
            // Focus (re)gained on this thread: re-advise the layout sink the
            // focus-loss arm unadvised (#191 finding 3) — a keyboard-focus
            // cycle need not produce a thread-mgr document focus change.
            let dim = self.last_document_mgr();
            self.advise_text_layout_sink(dim.as_ref());
            // Re-run the foreground rule.
            self.sync_mode_pill_visibility();
        }
        Ok(())
    }

    /// Keys are FULLY processed here (weasel `_ProcessKeyEvent` +
    /// `_UpdateComposition` in OnTestKeyDown, KeyEventSink.cpp:76-100): some
    /// hosts deliver keys ONLY via the test sink — Illustrator/CUAS never
    /// calls OnKeyDown for keys we don't eat — and some call OnTestKeyDown
    /// multiple times per key (Word 2010). The pending flag dedups the hosts
    /// that deliver both.
    fn OnTestKeyDown(&self, pic: Ref<ITfContext>, wparam: WPARAM, lparam: LPARAM) -> Result<BOOL> {
        let vk = wparam.0 as u32;
        let now = std::time::Instant::now();
        let pending_age = self
            .test_key_down_at
            .get()
            .map(|at| now.saturating_duration_since(at));
        if Self::test_key_duplicate(self.test_key_down_pending.get(), pending_age, vk, lparam.0) {
            return Ok(BOOL(1));
        }
        // A different VK while a stale pending entry exists (its matching
        // OnKeyDown never arrived) invalidates the pending entry — process
        // this key normally instead of swallowing it.
        self.test_key_down_pending.set(0);
        self.test_key_down_at.set(None);
        let eaten = self.process_key(&pic, vk, lparam.0);
        if eaten {
            self.test_key_down_pending.set(vk);
            self.test_key_down_at.set(Some(now));
        }
        Ok(BOOL(eaten as i32))
    }

    fn OnKeyDown(&self, pic: Ref<ITfContext>, wparam: WPARAM, lparam: LPARAM) -> Result<BOOL> {
        let vk = wparam.0 as u32;
        let pending = self.test_key_down_pending.replace(0);
        self.test_key_down_at.set(None);
        if pending != 0 && pending == vk {
            // Already processed (and eaten) in OnTestKeyDown.
            return Ok(BOOL(1));
        }
        // Stale pending entry for a different VK: already cleared — process
        // this key normally.
        Ok(BOOL(self.process_key(&pic, vk, lparam.0) as i32))
    }

    fn OnTestKeyUp(&self, _pic: Ref<ITfContext>, wparam: WPARAM, _lparam: LPARAM) -> Result<BOOL> {
        // A released key ends the dedup window: the next keydown with the
        // same VK is a NEW press, not Word 2010's duplicate callback.
        self.clear_pending_test_key(wparam.0 as u32);
        Ok(BOOL(0))
    }
    fn OnKeyUp(&self, _pic: Ref<ITfContext>, wparam: WPARAM, _lparam: LPARAM) -> Result<BOOL> {
        self.clear_pending_test_key(wparam.0 as u32);
        Ok(BOOL(0))
    }
    fn OnPreservedKey(
        &self,
        _pic: Ref<ITfContext>,
        _rguid: *const windows::core::GUID,
    ) -> Result<BOOL> {
        // Required by the trait, but the mode-switch hotkey lives in the
        // config exe (§system-hotkey) — no preserved key is registered here.
        Ok(BOOL(0))
    }
}

impl ITfTextEditSink_Impl for TextService_Impl {
    /// weasel `OnEndEdit` (TextEditSink.cpp:20-57): fires on every document
    /// edit. If the SELECTION moved outside the composition range, the
    /// in-flight word is irrelevant — finalize it (Avro keeps the typed
    /// word) so the candidate window closes and arrow/ESC keys stop being
    /// claimed. Our own preedit updates keep the caret INSIDE the range.
    fn OnEndEdit(
        &self,
        pic: Ref<ITfContext>,
        ecreadonly: u32,
        peditrecord: Ref<ITfEditRecord>,
    ) -> Result<()> {
        let selection_changed = peditrecord
            .ok()
            .ok()
            // SAFETY: COM call on an interface obtained/validated above in the same function; out-params are locals; failures are handled, never unwrapped.
            .and_then(|r| unsafe { r.GetSelectionStatus().ok() })
            .map(|b| b.as_bool())
            .unwrap_or(false);
        if !selection_changed || !self.is_composing() {
            return Ok(());
        }
        let Some(ctx) = pic.ok().ok().cloned() else {
            return Ok(());
        };
        // SAFETY: COM call on an interface obtained/validated above in the same function; out-params are locals; failures are handled, never unwrapped.
        let comp_range = self
            .composition()
            .and_then(|comp| unsafe { comp.GetRange().ok() });
        let left = match comp_range {
            Some(range) => self.selection_outside(&ctx, ecreadonly, &range),
            None => false,
        };
        if left {
            crate::alog!("selection left composition range: finalizing word");
            // Bind first: the if-let scrutinee temporary would keep the Ref
            // alive across request()'s borrow_mut() (edition-2021) ->
            // BorrowMutError panic.
            let last = self.last_ctx.borrow().clone();
            if let Some(last) = last {
                let _ = self.request(&last, SessionAction::Commit);
            }
        }
        Ok(())
    }
}

impl TextService_Impl {
    /// If the config app bumped `SettingsVersion`, re-read the registry
    /// options and the user dict (a version counter, not a signal-event, so
    /// EVERY host reloads).
    fn refresh_settings_if_changed(&self) {
        let ver = crate::settings::settings_version();
        if ver == self.settings_ver.get() {
            return;
        }
        crate::alog!("settings version {ver}: re-reading registry");
        self.settings_ver.set(ver);
        // The debug flag reloads with everything else so YES→NO goes quiet
        // without a host restart (release gate #66).
        crate::log::set_enabled(crate::settings::debug_logging());
        self.latin_preedit
            .set(crate::settings::load_latin_preedit());
        let mut engine = self.engine.borrow_mut();
        engine.options = crate::settings::load_engine_options();
        // user.dict may have changed in the config GUI — reload the merged dict.
        engine.with_autocorrect(crate::settings::load_autocorrect_dict());
        drop(engine);
        // The pill tracks TouchModePill at runtime (created/destroyed on
        // this thread — the keystroke's thread IS the UI thread; #133
        // Ruling C).
        self.refresh_mode_pill();
    }

    /// #133 fix 3 (Ruling A=c): read the focused range's input scope
    /// (every read is logged) and apply the password-only suppression.
    /// Fail-open everywhere: unreadable scope, empty set, `IS_ENUMSTRING` —
    /// none suppress.
    fn input_scope_suppresses(&self, ctx: &ITfContext) -> bool {
        crate::input_scope::read_focused(self.client_id.get(), ctx)
            .as_deref()
            .is_some_and(crate::input_scope::suppresses)
    }

    /// The per-key `pfEaten` decision, shared verbatim by `OnTestKeyDown`
    /// and `OnKeyDown`. App shortcuts (Ctrl/Alt/Win) always pass through.
    fn eat_key(&self, vk: u32, ch: char) -> BOOL {
        // Fail-safes first (#133 fix 4): a host-disabled keyboard or a
        // closed OPENCLOSE means the host wants no claims — claim nothing,
        // fail-open. (The password input-scope suppression runs after this
        // gate in process_key; it needs the focused context to decide.)
        if self.keyboard_disabled.get() || !self.compartment_open.get() {
            self.publish_composed_value(false);
            return BOOL(0);
        }
        if modifiers_pressed() {
            return BOOL(0);
        }
        // Selection-owner rule: only when the host ACTUALLY integrated
        // (SetIntegrationStyle promises to drive selection via the element's
        // OnKeyDown) do we yield Up/Down/Enter/Esc — otherwise they would be
        // ownerless.
        if self.uiless_active.get() && self.integrated_style.get() {
            match vk {
                VK_UP | VK_DOWN | VK_ESCAPE => return BOOL(0),
                // #132: yield Enter to the element unless the user navigated
                // the prediction strip — a passive strip releases Enter to
                // the key sink and on through to the app.
                VK_RETURN => {
                    let e = self.engine.borrow();
                    if !predicting_enter_picks(e.predicting(), e.manually_selected()) {
                        return BOOL(0);
                    }
                }
                _ => {}
            }
        }
        // Session gate (see `session_gate_passes`).
        let gate = self.session_gate_passes();
        // Publish what this key proves - the tray, pill and footer must never
        // show a stale on/off. Transition-driven and reusing the gate answer
        // just computed, so it costs nothing per key.
        self.publish_composed_value(
            !self.keyboard_disabled.get() && self.compartment_open.get() && gate,
        );
        if !gate {
            return BOOL(0);
        }
        // VK_PACKET (software keyboards / SendInput unicode): the char comes
        // from the LPARAM scan field, not the VK — feed it to the engine gate
        // so `is_key_needed`'s VK_PACKET arms can decide (engine.rs:763/788).
        let ch = if vk == avro_keyboard_parser::engine::vk::VK_PACKET {
            ch
        } else {
            vk_to_char(vk)
        };
        let needed = self
            .engine
            .borrow()
            .is_key_needed(vk, ch, self.is_composing());
        BOOL(needed as i32)
    }

    /// The session-active half of `eat_key`'s gate: per-thread activation
    /// outlives a session-default switch-out, and GetActiveProfile answers
    /// stale-ours after a programmatic switch — the thread's OWN HKL is
    /// ground truth for the keystroke at hand. Our en-US profile being
    /// session-active passes despite an English HKL (deliberate input
    /// method). Fail-open by design.
    fn session_gate_passes(&self) -> bool {
        // #179-style test seam: the gate reads the REAL thread HKL and the
        // TSF profile, neither of which a unit test can seed (changing the
        // desktop keyboard layout is not hermetic). Tests force the answer;
        // compiled out of non-test builds.
        #[cfg(test)]
        if let Some(forced) = SESSION_GATE_OVERRIDE.with(|c| c.get()) {
            return forced;
        }
        let hkl_bangla = crate::active::thread_layout_is_bangla();
        let english_ours = crate::active::session_profile_is_english_avro();
        let session_ours = crate::active::we_are_session_active();
        let session_us = crate::active::gate_passes(session_ours, hkl_bangla, english_ours);
        if session_us != self.was_session_us.get() {
            crate::alog!(
                "session-active gate: ours={} hkl_bangla={} en_avro={} (was={})",
                session_ours,
                hkl_bangla,
                english_ours,
                self.was_session_us.get()
            );
            self.was_session_us.set(session_us);
            // The gate flipped: the published composed mode is stale until
            // the next key re-syncs - force that sync to re-publish.
            self.last_composed.set(None);
        }
        session_us
    }

    /// Publish what the NEXT keystroke in this thread will do, when it
    /// CHANGES: `ModeOpen.<tid>` = gate AND openclose AND not-disabled. This
    /// is the one value that equals "typing produces Bangla", so the tray
    /// badge, the pill and the settings footer can all read it instead of
    /// guessing from HKL or the compartment. Transition-driven: the registry
    /// write happens only when the answer flips, never per keystroke.
    fn sync_composed_mode(&self) {
        let composed = !self.keyboard_disabled.get()
            && self.compartment_open.get()
            && self.session_gate_passes();
        self.publish_composed_value(composed);
    }

    /// The write half of [`sync_composed_mode`], for callers that already
    /// hold the gate answer (the per-key path must not run the gate twice).
    fn publish_composed_value(&self, composed: bool) {
        if self.last_composed.get() == Some(composed) {
            return;
        }
        self.last_composed.set(Some(composed));
        // SAFETY: pointerless Win32 thread/state query; nothing to violate.
        let tid = unsafe { windows::Win32::System::Threading::GetCurrentThreadId() };
        // The pill is a MODE indicator, not a compartment indicator: its
        // face follows what typing will actually do, or it claims Bangla
        // while the gate passes keys through as Latin.
        let pill = *self.mode_pill.borrow();
        if let Some(pill) = pill {
            pill.set_open(composed);
        }
        crate::settings::publish_composed_mode(tid, composed);
        crate::alog!("composed mode: {composed} (thread {tid})");
    }

    /// The shared composition sink (created lazily, kept for the service
    /// lifetime — TSF AddRefs its own reference at StartComposition).
    pub(crate) fn composition_sink(&self) -> ITfCompositionSink {
        if let Some(sink) = self.composition_sink.borrow().as_ref() {
            return sink.clone();
        }
        // Strong self-reference: the host may call `OnCompositionTerminated`
        // after `Deactivate` released the service-side references — the sink
        // pins the service itself for exactly its lifetime (an owned
        // interface ref; AddRef at construction, release at sink drop).
        let iface_ref: windows::core::InterfaceRef<'_, ITfTextInputProcessorEx> =
            self.as_interface_ref();
        let iface: ITfCompositionSink = CompositionSink {
            svc: self as *const _,
            keep_alive: iface_ref.to_owned(),
        }
        .into_object()
        .into_interface();
        *self.composition_sink.borrow_mut() = Some(iface.clone());
        iface
    }

    /// T5: a candidate row was clicked — classic `ListClick` (:502-505):
    /// select the picked candidate AND commit the word immediately. Two
    /// sessions, serial ordering guarantees SelectIndex runs first (rewrites
    /// the preedit + persists the choice), then Commit finalizes.
    pub(crate) fn on_candidate_clicked(&self, idx: usize) {
        let ctx = self.last_ctx.borrow().clone(); // bind first (see OnEndEdit)
        if let Some(ctx) = ctx {
            if self.engine.borrow().predicting() {
                // A clicked prediction PICKS it (insert + chain) — there is
                // no in-flight word to SelectIndex+Commit.
                let _ = self.request(&ctx, SessionAction::PredictSelect(idx));
                return;
            }
            let _ = self.request(&ctx, SessionAction::SelectIndex(idx));
            let _ = self.request(&ctx, SessionAction::Commit);
        }
    }

    /// Close the Predicting strip (Esc / any released key). Not a text
    /// operation — no edit session; the refresh now finds no predicting
    /// state and hides the window + ends any UILess element.
    pub(crate) fn dismiss_predictions(&self) {
        self.engine.borrow_mut().leave_predicting();
        self.refresh_candidate_window();
    }

    /// How long a `test_key_down_pending` entry stays eligible for dedup.
    /// Word 2010's duplicate OnTestKeyDown calls arrive back-to-back (same
    /// input event, microseconds apart); a human re-press of the same key
    /// takes tens of milliseconds at minimum, and auto-repeat is excluded by
    /// the previous-key-state bit. 50 ms is orders of magnitude above the
    /// duplicate gap and below any real repeat, so the window only ever
    /// saves one key in a host that delivers neither key-up nor OnKeyDown.
    const TEST_KEY_DEDUP_WINDOW: std::time::Duration = std::time::Duration::from_millis(50);

    /// Is this OnTestKeyDown call a duplicate of the pending one? ONLY the
    /// Word-2010 shape (same VK, same key event, answered twice) dedups:
    /// - VK_PACKET is never a duplicate: every packet is a distinct
    ///   character (OSK/SendInput), so two identical taps must both reach
    ///   `process_key`;
    /// - an auto-repeat (LPARAM bit 30 = previous key state) is a new key
    ///   event, not a duplicate callback;
    /// - the entry expires after `TEST_KEY_DEDUP_WINDOW`;
    /// - a key-up clears it (`clear_pending_test_key`), so a re-press after
    ///   release is always processed.
    fn test_key_duplicate(
        pending_vk: u32,
        pending_age: Option<std::time::Duration>,
        vk: u32,
        lparam: isize,
    ) -> bool {
        let auto_repeat = (lparam as usize) & (1 << 30) != 0;
        pending_vk != 0
            && pending_vk == vk
            && vk != avro_keyboard_parser::engine::vk::VK_PACKET
            && !auto_repeat
            && pending_age.is_some_and(|age| age <= Self::TEST_KEY_DEDUP_WINDOW)
    }

    /// Forget the OnTestKeyDown dedup entry when `vk` is released (a pending
    /// entry for a different VK belongs to a key that is still down).
    fn clear_pending_test_key(&self, vk: u32) {
        if self.test_key_down_pending.get() == vk {
            self.test_key_down_pending.set(0);
            self.test_key_down_at.set(None);
        }
    }

    /// Shared key processing (weasel `_ProcessKeyEvent` shape) — called from
    /// both OnTestKeyDown and OnKeyDown. Returns the eaten decision, which
    /// must be identical in both. Advances nothing outside an edit session;
    /// per-key state (settings poll) is hoisted here so TestKeyDown-only
    /// hosts (Illustrator/CUAS) behave like everyone else.
    fn process_key(&self, pic: &Ref<'_, ITfContext>, vk: u32, lparam: isize) -> bool {
        // VK_PACKET (software keyboards / SendInput unicode): the character
        // rides in the LPARAM scan field — decode once, use it for both the
        // eaten decision and the routing below (#133; weasel KeyEventSink
        // reads the same field).
        let packet_char = if vk == avro_keyboard_parser::engine::vk::VK_PACKET {
            vk_packet_wchar(lparam)
        } else {
            '\0'
        };
        // Stamp the keystroke start (the settings poll is part of the
        // per-keystroke cost); DoEditSession logs the total.
        self.keystroke_t0.set(Some(std::time::Instant::now()));
        // Poll the settings version once per keystroke so changed settings
        // apply in every already-open app without a re-activation.
        self.refresh_settings_if_changed();
        let eaten = self.eat_key(vk, packet_char).as_bool();
        // #133 fix 3 (Ruling A=c): a password-scope focused range suppresses
        // composition — fail-safe wins over OPENCLOSE (this check runs only
        // where the gate would claim a key; a closed compartment already
        // passed nothing above). Every other scope fails open. The read also
        // logs scopes + dwStaticFlags (Ruling B) as Phase-B baseline data.
        let Some(ctx) = pic.ok().ok().cloned() else {
            return eaten; // no context to mutate — just the eaten decision
        };
        let eaten = if eaten && self.input_scope_suppresses(&ctx) {
            crate::alog!("input scope: password scope suppresses (vk=0x{:02X})", vk);
            false
        } else {
            eaten
        };
        // Read once — no engine borrow is held across the routing below.
        let predicting = self.engine.borrow().predicting();
        crate::alog!(
            "process_key vk=0x{:02X} eaten={} composing={} predicting={}",
            vk,
            eaten,
            self.is_composing(),
            predicting
        );
        if eaten {
            // Any in-app keystroke supersedes an assistive-tech pending
            // selection (the Enter/Space commit in the non-eaten branch is
            // the only consumer — see below).
            if self.take_uia_pending().is_some() {
                crate::alog!("a11y: UIA pending selection superseded by key");
            }
            if vk == VK_BACK {
                let _ = self.request(&ctx, SessionAction::Backspace);
            } else if vk == VK_UP {
                // Candidate navigation keys — claimed by eat_key only while
                // the engine reports a selectable list (classic :1050-1081).
                let _ = self.request(&ctx, SessionAction::SelectPrev);
            } else if vk == VK_DOWN || vk == VK_TAB {
                let _ = self.request(&ctx, SessionAction::SelectNext);
            } else if vk == VK_PRIOR || vk == VK_NEXT {
                // Page through long candidate lists (the window shows at
                // most `visible_row_count` rows).
                let _ = self.request(
                    &ctx,
                    if vk == VK_PRIOR {
                        SessionAction::SelectPagePrev
                    } else {
                        SessionAction::SelectPageNext
                    },
                );
            } else if vk == VK_ESCAPE {
                if predicting {
                    // Esc DISMISSES the prediction strip — there is no
                    // in-flight word to commit-and-stay.
                    self.dismiss_predictions();
                } else {
                    // Commit-and-stay: the word remains, the buffer resets
                    // (classic VK_ESCAPE :1105-1113).
                    let _ = self.request(&ctx, SessionAction::Commit);
                }
            } else if predicting && vk == VK_RETURN {
                // Enter inserts the SELECTED prediction (default row 1;
                // arrows move it). Digits TYPE — see the Char arm below.
                let idx = self.engine.borrow().selected_index().unwrap_or(0);
                let _ = self.request(&ctx, SessionAction::PredictSelect(idx));
            } else if !swallow_key(vk) || vk == avro_keyboard_parser::engine::vk::VK_PACKET {
                if predicting {
                    // A word-STARTER key dismisses the strip so it opens the
                    // next word's composition instead of leaking through the
                    // base layout as Latin. Digits included: literal digits
                    // must type (classic top-row digit → Bangla numeral in a
                    // fresh word).
                    self.dismiss_predictions();
                }
                // VK_PACKET is exempted from the swallow guard above: it is
                // "unmapped" by vk_to_char ('\0') but carries its character
                // in the LPARAM scan field, so it must route below.
                //
                // Claimed-but-unmapped keys (VK_INSERT 0x2D, VK_SEPARATOR
                // 0x6C) are swallowed by Avro; vk_to_char yields '\0' —
                // eaten, but no edit session so a literal NUL is never
                // inserted.
                //
                // VK_DECIMAL (0x6E): classic feeds the TWO-char ".`" —
                // `AddStr('.`')` (clsE2BCharBased.pas:493-495) — which
                // Dot() collapses to a literal PERIOD, unlike the OEM '.'
                // key whose lone '.' gives a dāri. Route it through
                // translate_seq like the PipeToDot `|` key (audit #118, F-1;
                // `vk_to_char` still maps it to '.' for the key gate).
                if vk == avro_keyboard_parser::engine::vk::VK_DECIMAL {
                    let _ = self.request(&ctx, SessionAction::CharSeq(".`"));
                } else if vk == avro_keyboard_parser::engine::vk::VK_PACKET {
                    // Software-injected text: the decoded char routes where a
                    // typed key's char would — same composition pipeline
                    // (#133). A '\0' packet (surrogate half / empty unit)
                    // requests nothing: never insert a literal NUL.
                    if packet_char != '\0' {
                        let _ = self.request(&ctx, SessionAction::Char(packet_char));
                    }
                } else {
                    let ch = vk_to_char(vk);
                    let _ = self.request(&ctx, SessionAction::Char(ch));
                }
            }
            true
        } else {
            // Non-eaten key while composing ends the word — space, enter,
            // punctuation — BEFORE the key reaches the app (the Illustrator
            // path: CUAS never delivers OnKeyDown for keys we don't eat, so
            // the finalize must happen here). Bare modifiers don't end the
            // word; the key passes through (pfEaten = 0). #179 ruling
            // (2026-11-20): this includes Ctrl/Alt/Win-modified app
            // shortcuts — "finish the word, then copy" — a deliberate
            // divergence from classic's ride-through (clsE2BCharBased.pas
            // :1384-1390); exempting them is a future deliberate change.
            match non_eaten_key_action(
                self.is_composing(),
                predicting,
                vk,
                self.uiless_active.get(),
                self.integrated_style.get(),
            ) {
                NonEatenAction::CommitBeforePassThrough => {
                    // An assistive-tech Select + Enter/Space commits the
                    // chosen row (SelectIndex is OOB-safe — stale indices
                    // no-op). Serial sessions: select runs first.
                    if let Some(idx) = self.take_uia_pending() {
                        let _ = self.request(&ctx, SessionAction::SelectIndex(idx));
                    }
                    if vk == VK_SPACE && !modifiers_pressed() {
                        // #131: eat Space and insert it inside the commit
                        // session — pass-through loses the ordering race in
                        // hosts that defer the edit session (the app inserts
                        // at the composition-start caret first, stranding the
                        // space before the word). Both sync+async refused
                        // (dead context) -> Err -> not eaten, app inserts.
                        return self
                            .request(&ctx, SessionAction::CommitThenInsert(" ".into()))
                            .is_ok();
                    }
                    match separator_for(vk, packet_char, modifiers_pressed()) {
                        Some(sep) => {
                            // Hybrid: if a sync-only Commit demonstrably ran,
                            // the caret is snapped and the app's own insertion
                            // lands after the word — pass through as today. If
                            // sync was refused, nothing is queued yet: eat and
                            // insert the separator in-session.
                            if self.request_sync_only(&ctx, SessionAction::Commit) {
                                false
                            } else {
                                self.request(&ctx, SessionAction::CommitThenInsert(sep))
                                    .is_ok()
                            }
                        }
                        None => {
                            let _ = self.request(&ctx, SessionAction::Commit);
                            false
                        }
                    }
                }
                NonEatenAction::DismissPredictions => {
                    // Any released key while Predicting dismisses the strip
                    // FIRST — the next letter then starts a fresh composition
                    // normally, and space/enter stay the app's.
                    self.dismiss_predictions();
                    false
                }
                NonEatenAction::ElementOwns
                | NonEatenAction::BareModifierPassThrough
                | NonEatenAction::PassThrough => false,
            }
        }
    }

    /// Focus loss mid-word: finalize (commit) through the last session
    /// context — Avro semantics keep the typed text; never lose the word.
    fn finalize_word_on_focus_loss(&self, why: &str) {
        if !self.is_composing() {
            return;
        }
        let ctx = self.last_ctx.borrow().clone(); // bind first (see OnEndEdit)
        if let Some(ctx) = ctx {
            crate::alog!("{}: committing word", why);
            let _ = self.request(&ctx, SessionAction::Commit);
        } else {
            // No context to finalize through - drop all word state. If a
            // composition is still open the host will terminate it (the
            // sink resets again, harmlessly).
            self.engine.borrow_mut().reset();
            self.composition.borrow_mut().take();
            // Never leave a UILess element (or the key yield it implies)
            // outliving the word.
            self.end_uiless_element();
            crate::alog!("{}: no context, word state dropped", why);
        }
    }

    /// weasel `_InitTextEditSink`: advise `ITfTextEditSink` on the top
    /// context of `dim` (unadvising any previous). `None` just unadvises.
    /// Same shape as `advise_text_layout_sink`: unadvise-then-advise, each
    /// sink keeping its own ctx/cookie pair.
    fn init_text_edit_sink(&self, dim: Option<&ITfDocumentMgr>) {
        let top = dim.and_then(|dim| {
            // SAFETY: read-only document-manager query; out is an owned interface ref.
            unsafe { dim.GetTop().ok() }
        });
        self.init_text_edit_sink_ctx(top.as_ref());
    }

    /// [`init_text_edit_sink`] on an already-resolved top context (push/pop
    /// paths have the context itself, not a document manager).
    fn init_text_edit_sink_ctx(&self, top: Option<&ITfContext>) {
        self.unadvise_text_edit_sink();
        let Some(top) = top else { return };
        // SAFETY: COM call on an interface obtained/validated above in the same function; out-params are locals; failures are handled, never unwrapped.
        unsafe {
            let Ok(source) = top.cast::<ITfSource>() else {
                return;
            };
            if let Ok(cookie) = source.AdviseSink(&ITfTextEditSink::IID, self.as_interface_ref()) {
                self.text_edit_sink_cookie.set(cookie);
                *self.text_edit_sink_ctx.borrow_mut() = Some(top.clone());
            }
        }
    }

    /// Idempotent: unadvise the text-edit sink from the remembered context.
    /// #197 symmetry fix: mirrors `unadvise_text_layout_sink` — Deactivate
    /// previously released only the layout sink, leaving the text-edit sink
    /// advised on a context that can outlive the activation. Safe to call
    /// repeatedly (focus loss may already have unadvised before Deactivate):
    /// the context is taken first, so a second call finds `None` and no-ops.
    fn unadvise_text_edit_sink(&self) {
        let old = self.text_edit_sink_ctx.borrow_mut().take();
        if let Some(old_ctx) = old {
            // SAFETY: unadvise with the cookie returned by the matching AdviseSink earlier in this object's lifetime.
            unsafe {
                if let Ok(source) = old_ctx.cast::<ITfSource>() {
                    let _ = source.UnadviseSink(self.text_edit_sink_cookie.get());
                }
            }
            self.text_edit_sink_cookie.set(u32::MAX);
        }
    }

    /// Mirror of `init_text_edit_sink` for `ITfTextLayoutSink`: advise on the
    /// focused document's top context (unadvising any previous first); `None`
    /// just unadvises. Kept separate so each sink has its own ctx/cookie.
    fn advise_text_layout_sink(&self, dim: Option<&ITfDocumentMgr>) {
        let top = dim.and_then(|dim| {
            // SAFETY: read-only document-manager query; out is an owned interface ref.
            unsafe { dim.GetTop().ok() }
        });
        self.advise_text_layout_sink_ctx(top.as_ref());
    }

    /// [`advise_text_layout_sink`] on an already-resolved top context.
    fn advise_text_layout_sink_ctx(&self, top: Option<&ITfContext>) {
        self.unadvise_text_layout_sink();
        let Some(top) = top else { return };
        // SAFETY: COM call on an interface obtained/validated above in the same function; out-params are locals; failures are handled, never unwrapped.
        unsafe {
            let Ok(source) = top.cast::<ITfSource>() else {
                return;
            };
            if let Ok(cookie) = source.AdviseSink(&ITfTextLayoutSink::IID, self.as_interface_ref())
            {
                self.text_layout_sink_cookie.set(cookie);
                *self.text_layout_sink_ctx.borrow_mut() = Some(top.clone());
            }
        }
    }

    /// Idempotent: unadvise the layout sink from the remembered context. Safe
    /// to call repeatedly (focus loss may fire on more than one sink path).
    fn unadvise_text_layout_sink(&self) {
        let old = self.text_layout_sink_ctx.borrow_mut().take();
        if let Some(old_ctx) = old {
            // SAFETY: unadvise with the cookie returned by the matching AdviseSink earlier in this object's lifetime.
            unsafe {
                if let Ok(source) = old_ctx.cast::<ITfSource>() {
                    let _ = source.UnadviseSink(self.text_layout_sink_cookie.get());
                }
            }
            self.text_layout_sink_cookie.set(u32::MAX);
        }
    }

    /// weasel `IsRangeCovered` inverted: TRUE when the current selection
    /// sits OUTSIDE `comp_range` (comp.start <= sel.start AND comp.end >=
    /// sel.end is the covered case).
    pub(crate) fn selection_outside(
        &self,
        ctx: &ITfContext,
        ec: u32,
        comp_range: &ITfRange,
    ) -> bool {
        // SAFETY: GetSelection on the live context with edit cookie `ec` (an active session's document lock keeps it valid); out-arrays are locals.
        unsafe {
            let mut sel = [TF_SELECTION::default(); 1];
            let mut fetched = 0u32;
            let got = ctx
                .GetSelection(ec, TF_DEFAULT_SELECTION, &mut sel, &mut fetched)
                .is_ok();
            // MSDN: the caller must release TF_SELECTION.range. windows-rs
            // stores it in ManuallyDrop; take it out so the COM reference is
            // released on every path (on an error path it is None - nothing to
            // release).
            let sel_range = std::mem::ManuallyDrop::take(&mut sel[0].range);
            if !got || fetched != 1 {
                return false; // can't tell — assume inside (conservative)
            }
            let Some(sel_range) = sel_range else {
                return false;
            };
            let Ok(start_cmp) = comp_range.CompareStart(ec, &sel_range, TF_ANCHOR_START) else {
                return false;
            };
            let Ok(end_cmp) = comp_range.CompareEnd(ec, &sel_range, TF_ANCHOR_END) else {
                return false;
            };
            !(start_cmp <= 0 && end_cmp >= 0)
        }
    }

    /// Host cancelled our composition (focus switch, app override) — the
    /// external-abort boundary. Our OWN commit/cancel paths take() the
    /// composition BEFORE EndComposition (weasel ownership-drop), so a
    /// synchronous sink fire from our own end sees an empty cell and no-ops;
    /// a Some here means a genuine external termination.
    pub(crate) fn on_composition_terminated(&self) {
        if self.composition.borrow_mut().take().is_some() {
            self.engine.borrow_mut().reset();
            self.clear_caret_anchor();
            // Refresh now that the engine is empty: the refresh hides the
            // window + ends any UILess element (otherwise dead state
            // lingers — arrows pass through, ESC does nothing).
            self.refresh_candidate_window();
            crate::alog!("composition terminated by host; engine reset");
        }
    }

    /// Pure gate for the layout sink: only a genuine layout CHANGE while a
    /// word is in flight triggers a re-anchor. Factored out so the decision is
    /// testable without live TSF.
    fn layout_change_needs_reanchor(lcode: TfLayoutCode, composing: bool) -> bool {
        lcode.0 == TF_LC_CHANGE.0 && composing
    }

    /// Re-anchor through a read-only edit session so `GetTextExt` gets a real
    /// edit cookie (a layout callback has none — `ec = 0` would fail the
    /// document lock and silently no-op). Best-effort: a refused synchronous
    /// lock leaves the previous anchor untouched, and there is deliberately
    /// NO async retry (read-only observation, same fail-open deviation as the
    /// input-scope read in AGENTS.md § session-gate).
    fn reanchor_from_layout(&self, ctx: &ITfContext) {
        let iface_ref: windows::core::InterfaceRef<'_, ITfTextInputProcessorEx> =
            self.as_interface_ref();
        let session: ITfEditSession = crate::edit_session::LayoutAnchorSession::new(
            self as *const _,
            iface_ref.to_owned(),
            ctx.clone(),
        )
        .into_object()
        .into_interface();
        // SAFETY: read-only session request on the live context with the real
        // TfClientId from Activate and explicit TF_ES_READ|TF_ES_SYNC; a Cell
        // read cannot span the COM call (AGENTS panic-safety rule).
        let client = self.client_id.get();
        if let Err(e) = unsafe { ctx.RequestEditSession(client, &session, TF_ES_READ | TF_ES_SYNC) }
        {
            crate::alog!(
                "layout reanchor: edit session refused hr={:?} — fail open",
                e.code()
            );
        }
    }

    /// Capture the TSF-authoritative caret line box (screen coordinates via
    /// `GetTextExt`, inside the session that just moved it) — the primary
    /// positioning source. While a composition is open the anchor is the
    /// FULL composition range's box: a collapsed-caret x JITTERS during
    /// Bengali composition (cluster reordering) — word-start anchoring is
    /// stable. A failed capture never downgrades a good anchor mid-word.
    pub(crate) fn capture_caret_anchor(&self, ctx: &ITfContext, ec: u32) {
        // SAFETY: COM call on an interface obtained/validated above in the same function; out-params are locals; failures are handled, never unwrapped.
        let anchor = unsafe {
            (|| -> Option<RECT> {
                let range: ITfRange = match self.composition.borrow().as_ref() {
                    Some(comp) => comp.GetRange().ok()?,
                    None => {
                        let mut sel = [TF_SELECTION::default()];
                        let mut fetched = 0u32;
                        ctx.GetSelection(ec, TF_DEFAULT_SELECTION, &mut sel, &mut fetched)
                            .ok()?;
                        // MSDN: release TF_SELECTION.range. Taking it out of
                        // ManuallyDrop transfers ownership; the drop releases
                        // the COM reference.
                        let range = std::mem::ManuallyDrop::take(&mut sel[0].range);
                        if fetched == 0 {
                            return None;
                        }
                        let range = range?;
                        range.Collapse(ec, TF_ANCHOR_END).ok()?;
                        range
                    }
                };
                let view = ctx.GetActiveView().ok()?;
                let mut rc = RECT::default();
                let mut clipped = BOOL(0);
                view.GetTextExt(ec, &range, &mut rc, &mut clipped).ok()?;
                // GetTextExt returns SCREEN coordinates (documented) — do
                // NOT map client->screen via GetWnd (shifts anchors by the
                // host window origin). A collapsed caret range is zero-WIDTH
                // by definition: only a missing HEIGHT (or an all-origin box)
                // means "host doesn't know".
                if rc.bottom - rc.top <= 0 || (rc.left == 0 && rc.top == 0 && rc.right == 0) {
                    return None;
                }
                Some(rc)
            })()
        };
        if anchor.is_some() {
            *self.caret_anchor.borrow_mut() = anchor.map(|rc| (rc.left, rc.top, rc.bottom));
        }
        crate::alog!(
            "caret anchor [{}] (GetTextExt): {:?}",
            host_exe_for_log(),
            self.caret_anchor.borrow().map(|a| a.0)
        );
    }

    /// Drop the anchor (word ended) so the next word re-anchors instead of
    /// reusing the previous word's line.
    pub(crate) fn clear_caret_anchor(&self) {
        *self.caret_anchor.borrow_mut() = None;
    }

    /// The registered TfClientId, for read-only edit-session requests made
    /// from the reconversion function object (same apartment as the service).
    pub(crate) fn client_id(&self) -> u32 {
        self.client_id.get()
    }

    /// The focused document (UILess `GetDocumentMgr` answer).
    pub(crate) fn last_document_mgr(&self) -> Option<ITfDocumentMgr> {
        self.last_dim.borrow().clone()
    }

    /// Begin the UILess element for this word (weasel `StartUI` / DIME
    /// semantics — NOTE THE POLARITY): `pbShow == TRUE` → host says show
    /// your OWN window (the default non-UILess answer, e.g. Notepad) — end
    /// the element and use ours (returns false). `pbShow == FALSE` → UILess
    /// host (search box) draws from the element data (returns true; our
    /// window stays hidden).
    fn begin_uiless_element(&self) -> bool {
        let Some(mgr) = self.ui_mgr.borrow().clone() else {
            return false;
        };
        // Strong self-reference: keeps `svc` valid for exactly the element's
        // lifetime, even if the host holds the ELEMENT past our own handle.
        // (QI for IUnknown on a live object cannot fail; treat failure as
        // "no UILess this word".)
        let strong = {
            let iface: windows::core::InterfaceRef<'_, ITfTextInputProcessorEx> =
                self.as_interface_ref();
            iface.to_owned().cast().ok()
        };
        let Some(strong) = strong else {
            return false;
        };
        let element = crate::ui_element::CandidateUIElement::new(self as *const _, strong);
        let handle = crate::ui_element::CandidateUIElementHandle::new(element);
        // SAFETY: BeginUIElement with our own live element interface; show/id are local out-values, failure returns false (never unwrapped).
        unsafe {
            let mut show = BOOL(0);
            let mut id = 0u32;
            if let Err(e) = mgr.BeginUIElement(&handle.interface(), &mut show, &mut id) {
                crate::alog!(
                    "uiless: BeginUIElement FAILED in [{}] hr={:?}",
                    host_exe_for_log(),
                    e.code()
                );
                return false;
            }
            crate::alog!(
                "uiless: BeginUIElement in [{}] -> id={id} show={}",
                host_exe_for_log(),
                show.as_bool()
            );
            if show.as_bool() {
                let _ = mgr.EndUIElement(id);
                false
            } else {
                *self.uielement.borrow_mut() = Some(handle);
                self.uielement_id.set(id);
                self.uiless_active.set(true);
                crate::alog!("UILess element begun (host-drawn), id={id}");
                true
            }
        }
    }

    /// Push the current engine state to the host-drawn candidate list.
    fn update_uiless_element(&self) {
        if !self.uiless_active.get() {
            return;
        }
        let mgr = self.ui_mgr.borrow().clone(); // bind first (hygiene: no Ref across COM)
        if let Some(mgr) = mgr {
            // SAFETY: UpdateUIElement on the cached live ITfUIElementMgr with the id this service obtained at BeginUIElement.
            unsafe {
                let id = self.uielement_id.get();
                let r = mgr.UpdateUIElement(id);
                crate::alog!("uiless: UpdateUIElement id={id} ok={}", r.is_ok());
            }
        }
    }

    /// End the UILess element (word done / hide / deactivate).
    fn end_uiless_element(&self) {
        if !self.uiless_active.replace(false) {
            return;
        }
        let mgr = self.ui_mgr.borrow().clone(); // bind first (hygiene: no Ref across COM)
        if let Some(mgr) = mgr {
            // SAFETY: EndUIElement with the id this service obtained at BeginUIElement; best-effort by design.
            unsafe {
                let _ = mgr.EndUIElement(self.uielement_id.get());
            }
        }
        self.uielement.borrow_mut().take();
        self.integrated_style.set(false);
        crate::alog!("UILess element ended");
    }

    /// UILess `SetSelection` (host candidate clicked): route through the
    /// same session path as our own window's clicks.
    pub(crate) fn on_candidate_clicked_uiless(&self, idx: usize) {
        self.on_candidate_clicked(idx);
    }

    /// Armed by the element's SetIntegrationStyle (see the field).
    pub(crate) fn set_integrated_style(&self, on: bool) {
        self.integrated_style.set(on);
    }

    /// Touch-keyboard rect accessors for the InputPane handler
    /// (candidate_window.rs) and candidate placement.
    pub(crate) fn set_tkb_rect(&self, r: Option<RECT>) {
        *self.tkb_rect.borrow_mut() = r;
    }

    pub(crate) fn tkb_rect(&self) -> Option<RECT> {
        *self.tkb_rect.borrow()
    }

    /// Record an assistive-tech selection wish (UIA thread-safe by
    /// construction — atomic store only, no sessions, no borrows).
    pub(crate) fn request_uia_select(&self, idx: usize) {
        self.uia_pending_select
            .store(idx, std::sync::atomic::Ordering::Relaxed);
    }

    /// Take-and-clear the pending selection (UI thread only).
    fn take_uia_pending(&self) -> Option<usize> {
        let idx = self
            .uia_pending_select
            .swap(usize::MAX, std::sync::atomic::Ordering::Relaxed);
        (idx != usize::MAX).then_some(idx)
    }

    /// Current open/closed answer for the language-bar icon.
    pub(crate) fn is_compartment_open(&self) -> bool {
        self.compartment_open.get()
    }

    /// The DISABLED compartment changed at runtime: read the value (None =
    /// unset) and apply the flip.
    fn on_keyboard_disabled_compartment_change(&self) -> Result<()> {
        let comp = self.kb_disabled.borrow().clone(); // bind first (hygiene)
        let Some(comp) = comp else {
            return Ok(());
        };
        // SAFETY: COM call on an interface obtained/validated above in the same function; out-params are locals; failures are handled, never unwrapped.
        let v = unsafe { comp.GetValue() }
            .ok()
            .as_ref()
            .and_then(variant_i32);
        self.on_keyboard_disabled_change(v);
        Ok(())
    }

    /// The runtime KEYBOARD_DISABLED flip (#133 fix 4): a nonzero value
    /// means the host wants NO keyboard input (password/secure surfaces) —
    /// end any in-flight composition (Avro keeps the word) and suppress
    /// further keys until re-enabled. No notify toast: the host that
    /// disabled the keyboard owns the messaging.
    fn on_keyboard_disabled_change(&self, value: Option<i32>) {
        let disabled = value.unwrap_or(0) != 0;
        if disabled == self.keyboard_disabled.get() {
            return; // no flip — never re-finalize or log-spam
        }
        self.keyboard_disabled.set(disabled);
        crate::alog!(
            "keyboard disabled compartment: {}",
            if disabled { "set" } else { "cleared" }
        );
        if disabled {
            // Same treatment as an OPENCLOSE close: finalize (never lose
            // the word); the eat_key gate below suppresses the rest.
            self.finalize_word_on_focus_loss("keyboard disabled");
        }
    }

    /// Current KEYBOARD_DISABLED answer (tests only).
    #[cfg(test)]
    fn keyboard_disabled(&self) -> bool {
        self.keyboard_disabled.get()
    }

    /// Flip the OPENCLOSE compartment (language-bar / pill click).
    pub(crate) fn toggle_openclose(&self) {
        self.set_openclose(!self.compartment_open.get());
    }

    /// Set the OPENCLOSE compartment to `open` (true = Bangla conversion) and
    /// report whether that value is in force afterwards. SetValue's HRESULT
    /// is checked, then the value is READ BACK: a compartment can accept the
    /// call and keep its value, and the cached cell alone is not proof.
    fn set_openclose(&self, open: bool) -> bool {
        let comp = self.openclose.borrow().clone(); // bind first (hygiene)
        let Some(comp) = comp else {
            // No compartment (shouldn't happen): record the answer directly.
            self.apply_openclose(open);
            return true;
        };
        let var = windows::Win32::System::Variant::VARIANT::from(if open { 1i32 } else { 0i32 });
        // SAFETY: COM calls on an interface obtained/validated above in the same function; out-params are locals; failures are handled, never unwrapped.
        let (written, readback) = unsafe {
            let written = comp.SetValue(0, &var).is_ok();
            let readback = comp
                .GetValue()
                .ok()
                .and_then(|v| variant_i32(&v))
                .map(|v| v != 0);
            (written, readback)
        };
        // Keep the cell honest with what the compartment actually holds: the
        // OnChange sink does this on a real change, this covers a stale cell
        // when the value did not change (so no OnChange fires).
        if let Some(got) = readback {
            if got != self.compartment_open.get() {
                self.apply_openclose(got);
            }
        }
        openclose_took(written, readback, open)
    }

    /// Record one OPENCLOSE answer in the cell, the tray mirror and the pill
    /// face (the no-compartment path; the OnChange sink does this for real
    /// changes).
    fn apply_openclose(&self, open: bool) {
        self.compartment_open.set(open);
        crate::settings::publish_mode_open(open);
        self.sync_composed_mode();
    }

    /// Re-query icon/tooltip/status after a compartment change.
    pub(crate) fn refresh_langbar_icon(&self) {
        // Bind-before-call hygiene: clone the handle under the borrow and
        // let the borrow end BEFORE the COM call below (the bar may
        // synchronously re-enter our button inside OnUpdate).
        let handle = self.langbar_button.borrow().clone();
        if let Some(handle) = handle.as_ref() {
            handle.refresh();
        }
    }

    /// #133 Ruling C (option 1): create/destroy the floating mode pill per
    /// the TouchModePill setting and the thread's Bangla-profile answer.
    /// Created like the candidate window at Activate (hidden), and shown only
    /// when the foreground rule passes IN an editable text context (#24: the
    /// window is never shown over non-text apps; `pill_editable_context` is
    /// refreshed on document focus changes). Runs at Activate, on settings
    /// reload, and (via idempotence) is safe on any compartment change; UI
    /// thread in all three.
    fn refresh_mode_pill(&self) {
        let enabled = crate::settings::load_touch_pill_enabled();
        let bangla = crate::active::thread_layout_is_bangla();
        if !enabled || !bangla {
            if let Some(pill) = self.mode_pill.borrow_mut().take() {
                pill.destroy();
                crate::alog!("mode pill: destroyed");
            }
            return;
        }
        if self.mode_pill.borrow().is_none() {
            let Some(pill) =
                crate::candidate_window::ModePill::create(self as *const _, self.popup_owner())
            else {
                return;
            };
            *self.mode_pill.borrow_mut() = Some(pill);
            // A fresh pill starts at its default face: force the next sync
            // to set it even when the composed value did not change.
            self.last_composed.set(None);
            crate::alog!("mode pill: created");
        }
        // S1: every refresh re-evaluates visibility — the pill shows ONLY
        // while this thread owns the foreground. Two Bangla-profile apps
        // each keep their own pill object, but only the foreground thread's
        // is on screen (the QA S1 finding: pills were per-TIP-thread and
        // always visible).
        self.sync_composed_mode();
        self.sync_mode_pill_visibility();
    }

    /// #24: refresh the mode pill's text-input gate from the focused
    /// document (`last_dim`). [`crate::edit_session::context_is_editable`]
    /// runs an editable-range read under a real edit cookie; a refusal or a
    /// context with no editable range leaves the gate closed. Called on
    /// document focus changes (ITfThreadMgrEventSink::OnSetFocus) and on
    /// context push/pop, before re-applying the pill rule.
    pub(crate) fn update_pill_editable_context(&self) {
        // Clone the interface OUT of the RefCell before the probe: the
        // RequestEditSession below re-enters this host synchronously
        // (DoEditSession on this thread), and OnSetFocus starts with a
        // borrow_mut of the same cell - holding the Ref across the COM call
        // would panic 'RefCell already borrowed'.
        let dim = self.last_dim.borrow().clone();
        let ctx = dim.as_ref().and_then(|dim| {
            // SAFETY: read-only document-manager query on the interface stored at OnSetFocus; out is an owned interface ref.
            unsafe { dim.GetTop().ok() }
        });
        // #24 review: a document can flip read-only while it stays focused
        // (no push/pop, no focus event between), so a same-context skip on a
        // FOCUS transition would keep a stale gate. We always pay the probe
        // here; the push/pop paths keep the skip because they fire for every
        // transitory context and are not focus changes. A flip with no TSF
        // event at all is not observable without an app-implemented
        // ITfStatusSink - accepted: the pill is cosmetic and the gate fails
        // closed at the next probe.
        self.probe_pill_editable_context(ctx.as_ref(), true);
    }

    /// Probe `ctx` for an editable text range and store the gate answer.
    /// Shared by OnSetFocus and context push/pop (focus can move between
    /// contexts inside one document without another OnSetFocus, so a stale
    /// "editable" must not survive over a non-text surface). `None` (no
    /// focused document) closes the gate. With `force` false, skips ONLY
    /// when `ctx` is the context already probed - never merely because the
    /// pill does not exist (that skip was tried and broke a test: a pill
    /// created later would inherit a stale gate); focus transitions pass
    /// `force` true (see update_pill_editable_context).
    fn probe_pill_editable_context(&self, ctx: Option<&ITfContext>, force: bool) {
        if let Some(ctx) = ctx {
            if !force {
                let probed = self.pill_probed_ctx.borrow();
                if probed
                    .as_ref()
                    .is_some_and(|prev| Self::same_com_object(prev, ctx))
                {
                    return; // same context: skipped on push/pop only (see `force`)
                }
            }
        }
        let editable = ctx
            .is_some_and(|ctx| crate::edit_session::context_is_editable(self.client_id.get(), ctx));
        self.pill_editable_context.set(editable);
        *self.pill_probed_ctx.borrow_mut() = ctx.cloned();
        crate::alog!("pill: editable text context={}", editable);
    }

    /// COM identity compare for TSF contexts: a context is ONE COM object
    /// and TSF hands out the same interface pointer for it on this thread,
    /// so raw pointer equality answers "is this the context already
    /// probed". A false negative (different pointer, same context) costs
    /// one extra probe - the fail-safe direction; a false positive would
    /// need two live contexts at one address, impossible while both are
    /// held (the cached one and the argument).
    fn same_com_object(a: &ITfContext, b: &ITfContext) -> bool {
        std::ptr::eq(a.as_raw(), b.as_raw())
    }

    /// #24: defer an editable-context re-probe to our pill window's message
    /// loop (see OnPopContext - the pop may not have completed when the
    /// callback runs). Returns false when no pill window exists.
    fn post_deferred_pill_probe(&self) -> bool {
        let pill = *self.mode_pill.borrow();
        pill.is_some_and(|pill| pill.post_probe())
    }

    /// S1: apply the foreground rule to this thread's pill (`pill_visible` —
    /// the badge's foreground matching mirrored). Clicks still toggle only
    /// this thread's compartment, but per-thread visibility makes the
    /// visible pill BE the foreground thread's pill. Runs on the TIP thread
    /// in every path (refresh, OnSetFocus, the foreground WinEvent hook).
    /// #24: the rule also requires an editable text context
    /// (`pill_editable_context`, refreshed on document focus changes).
    pub(crate) fn sync_mode_pill_visibility(&self) {
        let Some(pill) = *self.mode_pill.borrow() else {
            return; // ModePill is Copy — the borrow ends before any Win32 call
        };
        // The right-click menu runs a modal loop on this thread: a queued
        // probe or foreground WinEvent dispatched inside it must not hide
        // (and thereby dismiss) the menu's owner.
        if crate::candidate_window::pill_menu_open() {
            return;
        }
        if self.mode_pill_should_show() {
            // #164: with no strip on screen the pill anchors to the caret line
            // TSF last reported (the same box the strip follows); the
            // foreground corner stays the fallback when no anchor exists.
            let caret = *self.caret_anchor.borrow();
            pill.show_near_foreground(caret);
        } else {
            pill.hide();
        }
    }

    /// The ONE pill visibility decision for this thread: the
    /// foreground/editable rule plus the per-app opt-out veto, read live.
    /// Shared by `sync_mode_pill_visibility` and the candidate strip's
    /// anchor path, so typing in an opted-out app cannot re-show the pill.
    fn mode_pill_should_show(&self) -> bool {
        // The global switch is part of the decision, not just creation: a
        // "Hide pill" from the pill menu (TouchModePill=NO) takes effect on
        // the very next sync, before the settings-version reload destroys
        // the window.
        if !crate::settings::load_touch_pill_enabled() {
            return false;
        }
        // SAFETY: pointerless Win32 thread/state query; nothing to violate.
        let self_tid = unsafe { windows::Win32::System::Threading::GetCurrentThreadId() };
        let (fg_tid, fg_pid) = crate::candidate_window::foreground_owner();
        crate::candidate_window::pill_show_decision(
            self_tid,
            std::process::id(),
            fg_tid,
            fg_pid,
            self.pill_editable_context.get(),
            crate::candidate_window::pill_hidden_for_foreground_pid(fg_pid),
        )
    }

    /// Apply one pill right-click command (#165): force the mode the pure
    /// decision asks for through the SAME OPENCLOSE path the pill click and
    /// the language bar use, then perform the hidden-list write.
    pub(crate) fn apply_pill_menu_action(
        &self,
        action: crate::candidate_window::PillMenuAction,
        app_exe: &str,
    ) {
        use crate::candidate_window::{Mode, PillHiddenWrite};
        if action.language_change == Some(Mode::Bangla) {
            self.force_bangla_mode();
        }
        match action.write_hidden {
            PillHiddenWrite::Global => {
                if crate::settings::set_touch_pill_enabled(false) {
                    crate::alog!("pill: global hide written");
                }
            }
            PillHiddenWrite::App => {
                // set_* returns true when the app was already listed -
                // report whether this click actually changed the list.
                let already = crate::settings::load_touch_pill_hidden_apps()
                    .iter()
                    .any(|a| a.eq_ignore_ascii_case(app_exe));
                if crate::settings::set_touch_pill_hidden_app(app_exe, true) {
                    crate::alog!("pill: app opt-out hidden=true changed={}", !already);
                }
            }
        }
        // Re-sync on every path: the menu deferred foreground/probe events
        // while it was open, and the writes above change the answer.
        self.sync_mode_pill_visibility();
    }

    /// Force Bangla conversion ON (#165): an idempotent SET, not a toggle -
    /// a stale cached cell must not leave the user in English with the pill
    /// hidden. [`Self::set_openclose`] checks the write's HRESULT and the
    /// read-back; a refusal is logged because the pill is gone afterwards.
    /// (The layout-vs-OPENCLOSE leg is separate: this is the in-DLL switch
    /// the pill click and language bar use, not the config exe's TIP switch.)
    fn force_bangla_mode(&self) {
        if !self.set_openclose(true) {
            crate::alog!("pill: force Bangla refused by the compartment");
        }
    }

    /// Apply our display attribute to the composition range so hosts style
    /// the preedit (thin solid underline, host-default colors). Best-effort:
    /// any failure leaves the host's default rendering (today's behavior).
    /// Same atom shape as the `GUID_PROP_LANGID` code in edit_session.rs.
    pub(crate) fn apply_display_attribute(&self, ctx: &ITfContext, ec: u32, range: &ITfRange) {
        let catmgr = self.category_mgr.borrow().clone(); // bind first (hygiene)
        let Some(catmgr) = catmgr else {
            return;
        };
        // SAFETY: COM call on an interface obtained/validated above in the same function; out-params are locals; failures are handled, never unwrapped.
        let Ok(prop) = (unsafe { ctx.GetProperty(&GUID_PROP_ATTRIBUTE) }) else {
            return;
        };
        let Ok(atom) =
            // SAFETY: COM call on an interface obtained/validated above in the same function; out-params are locals; failures are handled, never unwrapped.
            (unsafe { catmgr.RegisterGUID(&crate::display_attr::DISPLAYATTR_INPUT) })
        else {
            return;
        };
        let var = windows::Win32::System::Variant::VARIANT::from(atom as i32);
        // SAFETY: COM call on an interface obtained/validated above in the same function; out-params are locals; failures are handled, never unwrapped.
        unsafe {
            let _ = prop.SetValue(ec, range, &var);
        }
    }

    /// UILess `Finalize`/`Abort`: commit the word (Avro keeps the word).
    pub(crate) fn finalize_uiless(&self, _commit: bool) {
        // #132: a passive Predicting strip must not pick on finalize —
        // dismiss it and return (no in-flight word to commit either).
        let passive_predicting = {
            let engine = self.engine.borrow();
            engine.predicting() && !engine.manually_selected()
        };
        if passive_predicting {
            self.dismiss_predictions();
            return;
        }
        // While Predicting (navigated) the element's Enter picks the selected row
        // (chained) — there is no in-flight word to finalize.
        let picked = {
            let engine = self.engine.borrow();
            predicting_enter_picks(engine.predicting(), engine.manually_selected())
                .then(|| engine.selected_index().unwrap_or(0))
        };
        if let Some(idx) = picked {
            let ctx = self.last_ctx.borrow().clone();
            if let Some(ctx) = ctx {
                let _ = self.request(&ctx, SessionAction::PredictSelect(idx));
            }
            return;
        }
        let ctx = self.last_ctx.borrow().clone(); // bind first (see OnEndEdit)
        if let Some(ctx) = ctx {
            let _ = self.request(&ctx, SessionAction::Commit);
        }
    }

    /// Integration-style element key handling — the HOST's candidate list
    /// owns Up/Down/Enter/Esc while it is active (the key sink must not
    /// also claim them or selection double-steps). The element methods run
    /// in the host callback context — the same TSF-safe shape as the key
    /// sink itself (no unwraps, no borrow across the call).
    pub(crate) fn uiless_navigate(&self, next: bool) {
        let Some(ctx) = self.last_ctx.borrow().clone() else {
            return;
        };
        let _ = self.request(
            &ctx,
            if next {
                SessionAction::SelectNext
            } else {
                SessionAction::SelectPrev
            },
        );
    }

    pub(crate) fn uiless_commit(&self) {
        let Some(ctx) = self.last_ctx.borrow().clone() else {
            return;
        };
        let _ = self.request(&ctx, SessionAction::Commit);
        // Word ended: mirror the hide/element-end the key path gets from
        // its post-commit refresh.
        self.refresh_candidate_window();
    }

    /// True when `owner` differs from the owner `popup_owner` logged last
    /// (and records it). The owner is resolved on every keystroke while the
    /// strip shows, so only a CHANGE is worth a log line.
    fn popup_owner_changed(&self, owner: HWND) -> bool {
        // Some(handle), never None for a null HWND: a first resolution that
        // yields NO owner (foreign foreground) is a change worth a line.
        let owner = Some(owner.0 as isize);
        if self.popup_owner_last.get() == owner {
            return false;
        }
        self.popup_owner_last.set(owner);
        true
    }

    /// The popup owner follows the MS rule: the active view's document
    /// window (`ITfContextView::GetWnd`, promoted to its top-level ancestor
    /// that is still in-process), the thread focus window as fallback,
    /// the foreground window last (an MDI child view can make GetWnd
    /// non-root, where fg is the more correct owner; a foreign fg yields no
    /// owner). Each resolution logs only when the chosen owner changes. No
    /// RefCell borrow is held across the COM calls.
    fn popup_owner(&self) -> HWND {
        // SAFETY: COM call on an interface obtained/validated above in the same function; out-params are locals; failures are handled, never unwrapped.
        unsafe {
            let ctx = self.last_ctx.borrow().clone();
            if let Some(ctx) = ctx {
                if let Ok(view) = ctx.GetActiveView() {
                    if let Ok(wnd) = view.GetWnd() {
                        if !wnd.0.is_null() {
                            let owner = in_process_top(wnd);
                            // A foreign view window yields no owner: fall
                            // through to the next source instead of giving up
                            // (the UWP goal needs SOME owner).
                            if !owner.0.is_null() {
                                let root = GetAncestor(wnd, GA_ROOT);
                                if self.popup_owner_changed(owner) {
                                    crate::alog!(
                                        "popup_owner: src=view hwnd=0x{:X} root=0x{:X} owner=0x{:X}",
                                        wnd.0 as usize,
                                        root.0 as usize,
                                        owner.0 as usize
                                    );
                                }
                                return owner;
                            }
                        }
                    }
                }
            }
            let focus = GetFocus();
            if !focus.0.is_null() {
                let owner = in_process_top(focus);
                if !owner.0.is_null() {
                    if self.popup_owner_changed(owner) {
                        crate::alog!("popup_owner: src=focus hwnd=0x{:X}", owner.0 as usize);
                    }
                    return owner;
                }
            }
            // UWP hosts: our thread owns the app's CoreWindow; an owned popup
            // under it is not shell-cloaked (an unowned top-level is).
            let mut core = HWND::default();
            let _ = EnumThreadWindows(
                GetCurrentThreadId(),
                Some(find_core_window),
                LPARAM(&mut core as *mut HWND as isize),
            );
            if !core.0.is_null() {
                if self.popup_owner_changed(core) {
                    crate::alog!("popup_owner: src=core hwnd=0x{:X}", core.0 as usize);
                }
                return core;
            }
            // Foreground last, but only when it is in-process: a foreign
            // window must never become the popup's owner (it would tie the
            // popup's lifetime to another process).
            let fg = GetForegroundWindow();
            let owner = in_process_top(fg);
            if self.popup_owner_changed(owner) {
                // Log the CHOSEN owner, not fg: a foreign fg yields no owner.
                crate::alog!("popup_owner: src=fg hwnd=0x{:X}", owner.0 as usize);
            }
            owner // null when every source was foreign: no owner beats a foreign one
        }
    }

    pub(crate) fn refresh_candidate_window(&self) {
        let window_ref = self.candidate_window.borrow();
        let engine = self.engine.borrow();
        let composing = !engine.buffer().is_empty();
        // The Predicting state shares the same window/UILess machinery; not
        // gated on show_prev_window — `Predict` is its own switch.
        let predicting = engine.predicting();
        if (composing && engine.options.show_prev_window) || predicting {
            // New word (empty -> composing): restart the visible page at the
            // top; mid-word keeps the view so paging/arrows stay coherent.
            let new_word = !self.word_active.replace(true);
            if self.uiless_active.get() {
                drop(engine);
                drop(window_ref);
                self.update_uiless_element();
                return;
            }
            let Some(window) = window_ref.as_ref() else {
                return;
            };
            if new_word {
                window.reset_view();
            }
            // Caption row (#163): follows the Latin-preedit setting instead
            // of inverting it, and never repeats a row Engine::compose
            // already put in the list (see TextService::caption).
            let caption = self.caption(predicting);
            window.update(
                engine.last_candidates(),
                engine.selected_index(),
                caption.as_deref(),
                predicting,
            );
            let follow = engine.options.follow_caret;
            drop(engine);
            if follow || !window.is_visible() {
                // First show of a word: offer UILess; if the host takes over,
                // our window never appears.
                if !window.is_visible() && self.begin_uiless_element() {
                    drop(window_ref);
                    self.update_uiless_element();
                    return;
                }
                let anchor = *self.caret_anchor.borrow();
                // Own the popup to the host's top-level window (popup_owner:
                // GetWnd top-level ancestor → GetFocus → foreground; desktop
                // only when all three fail).
                let owner = self.popup_owner();
                window.set_owner(owner);
                window.show_at(anchor);
                // #133 Ruling C: the pill rides next to the strip (a no-op
                // when the strip didn't move; never reached in UILess hosts
                // — they return above).
                let pill = *self.mode_pill.borrow();
                if let Some(pill) = pill {
                    // Same decision as sync_mode_pill_visibility: the strip
                    // showing must not re-show a pill the per-app opt-out
                    // (or the foreground rule) hides. The right-click menu
                    // runs a modal loop on this thread, so while it is open
                    // leave the pill alone: hiding it would dismiss the menu
                    // the user is using.
                    if crate::candidate_window::pill_menu_open() {
                        // The menu owns the pill; neither move nor hide it.
                    } else if self.mode_pill_should_show() {
                        pill.anchor_next_to(window.hwnd());
                    } else {
                        pill.hide();
                    }
                }
            }
        } else {
            drop(engine);
            self.word_active.set(false);
            self.end_uiless_element();
            if let Some(window) = window_ref.as_ref() {
                window.hide();
            }
        }
    }

    /// Request an edit session — sakura discipline, see
    /// [`crate::edit_session::request_with_sync_fallback`]. TSF runs
    /// sessions serially, so ordering stays consistent for Ran and Queued
    /// outcomes.
    pub(crate) fn request(
        &self,
        ctx: &ITfContext,
        action: SessionAction,
    ) -> windows::core::Result<EditRequestState> {
        *self.last_ctx.borrow_mut() = Some(ctx.clone());
        let action_dbg = format!("{:?}", action);
        let ran = Rc::new(Cell::new(false));
        let session = self.build_edit_session(ctx, action, ran.clone());
        let client = self.client_id.get();
        let rctx = ctx.clone();
        let state = crate::edit_session::request_with_sync_fallback(
            // SAFETY: session request on the live context with explicit TF_ES_SYNC/ASYNC flags; no RefCell borrow spans the call (AGENTS panic-safety rule), and the callback advances the engine only when it actually runs.
            |flags| unsafe {
                rctx.RequestEditSession(client, &session, flags)
                    .and_then(|hr| {
                        if hr.is_ok() {
                            Ok(())
                        } else {
                            Err(windows::core::Error::from_hresult(hr))
                        }
                    })
            },
            || ran.get(),
        );
        crate::alog!(
            "request {} -> {:?}",
            action_dbg,
            state.as_ref().map_err(|e| e.code())
        );
        state
    }

    /// Shared session construction for [`TextService_Impl::request`] and
    /// [`TextService_Impl::request_sync_only`] — pinning, epoch and the
    /// `ran` cell are identical; only the request flags/ownership differ.
    fn build_edit_session(
        &self,
        ctx: &ITfContext,
        action: SessionAction,
        ran: Rc<Cell<bool>>,
    ) -> ITfEditSession {
        // Pin the service for the session's lifetime: a queued (TF_ES_ASYNC)
        // session can run after Deactivate released the service-side refs —
        // the session's owned interface ref then holds the only live
        // reference (an owned interface ref; AddRef here, release at drop).
        let iface_ref: windows::core::InterfaceRef<'_, ITfTextInputProcessorEx> =
            self.as_interface_ref();
        EditSession::new(
            self as *const _,
            iface_ref.to_owned(),
            ctx.clone(),
            action,
            ran,
            self.activation_epoch(),
        )
        .into_object()
        .into_interface::<ITfEditSession>()
    }

    /// #131 sync-only probe: request the session ONCE with
    /// `TF_ES_SYNC | TF_ES_READWRITE` and report whether the callback ran.
    /// The session object is dropped after the call — never queued, so a
    /// refused sync leaves nothing behind for the caller to fall back on.
    /// No log line here (the `request` log covers the fallback path).
    pub(crate) fn request_sync_only(&self, ctx: &ITfContext, action: SessionAction) -> bool {
        *self.last_ctx.borrow_mut() = Some(ctx.clone());
        let ran = Rc::new(Cell::new(false));
        let session = self.build_edit_session(ctx, action, ran.clone());
        let client = self.client_id.get();
        // SAFETY: session request on the live context with explicit sync flags; no RefCell borrow spans the call (AGENTS panic-safety rule).
        unsafe {
            let _ = ctx.RequestEditSession(client, &session, TF_ES_SYNC | TF_ES_READWRITE);
        }
        ran.get()
    }
}

/// Virtual-key codes used by the shell (superset of the engine's `vk` module).
const VK_BACK: u32 = 0x08;
const VK_TAB: u32 = 0x09;
const VK_ESCAPE: u32 = 0x1B;
const VK_RETURN: u32 = 0x0D;
const VK_SPACE: u32 = 0x20;
const VK_PRIOR: u32 = 0x21;
const VK_NEXT: u32 = 0x22;
const VK_UP: u32 = 0x26;
const VK_DOWN: u32 = 0x28;

#[cfg(test)]
thread_local! {
    /// #179 test seam (see `modifiers_pressed`): Some(true) = a modifier
    /// is held, Some(false) = none held, None = read the real state.
    static MODIFIERS_HELD_OVERRIDE: Cell<Option<bool>> = const { Cell::new(None) };
    /// Test seam for the session-active gate (see `session_gate_passes`):
    /// Some(x) forces the answer; None reads the real HKL/profile.
    static SESSION_GATE_OVERRIDE: Cell<Option<bool>> = const { Cell::new(None) };
    /// #136 test seam for the CapsLock-aware shift state (see
    /// `logical_shift_pressed`): Some(x) forces the answer; None reads the
    /// real keyboard lock state.
    static LOGICAL_SHIFT_OVERRIDE: Cell<Option<bool>> = const { Cell::new(None) };
}

/// True if a modifier (Ctrl/Alt/Win) is currently held — those combos are app
/// shortcuts and must never be eaten.
fn modifiers_pressed() -> bool {
    // #179 test seam: unit tests cannot seed the thread keyboard state
    // (GetKeyState reads real synchronized input; SendInput would mutate
    // global desktop state). Tests force the answer instead. Compiled out
    // of non-test builds — the DLL never sees this block.
    #[cfg(test)]
    {
        if let Some(held) = MODIFIERS_HELD_OVERRIDE.with(|c| c.get()) {
            return held;
        }
    }
    // SAFETY: pointerless Win32 thread/state query; nothing to violate.
    unsafe {
        (GetKeyState(0x11) as u16) & 0x8000 != 0 // VK_CONTROL
            || (GetKeyState(0x12) as u16) & 0x8000 != 0 // VK_MENU (Alt)
            || (GetKeyState(0x5B) as u16) & 0x8000 != 0 // VK_LWIN
            || (GetKeyState(0x5C) as u16) & 0x8000 != 0 // VK_RWIN
    }
}

/// True if `vk` is a bare modifier/lock keydown (Shift, Ctrl, Alt, Win, Caps,
/// NumLock, Scroll). These never end a word — they only modify the following
/// keystroke (e.g. the Shift before a capital letter).
fn is_modifier_vk(vk: u32) -> bool {
    matches!(
        vk,
        0x10 | 0x11 | 0x12 |       // VK_SHIFT, VK_CONTROL, VK_MENU
        0x14 |                      // VK_CAPITAL (Caps Lock)
        0x5B | 0x5C |              // VK_LWIN, VK_RWIN
        0x90 | 0x91 |              // VK_NUMLOCK, VK_SCROLL
        0xA0 | 0xA1 |              // VK_LSHIFT, VK_RSHIFT
        0xA2 | 0xA3 |              // VK_LCONTROL, VK_RCONTROL
        0xA4 | 0xA5 // VK_LMENU, VK_RMENU
    )
}

/// #131: the separator text a non-eaten key would insert itself when the
/// sync commit was refused (eat-and-insert fallback). Pure seam so the
/// table is pinnable without keys/OS state beyond `vk_to_char`'s shift
/// read. A held modifier never eats (app shortcuts pass through, #179).
fn separator_for(vk: u32, packet_char: char, modifier_held: bool) -> Option<String> {
    if modifier_held {
        return None;
    }
    if vk == VK_SPACE {
        return Some(" ".to_string());
    }
    if vk == VK_RETURN {
        return Some("\r\n".to_string());
    }
    if vk == avro_keyboard_parser::engine::vk::VK_PACKET {
        return (packet_char != '\0').then(|| packet_char.to_string());
    }
    match vk_to_char(vk) {
        '\0' => None,
        ch => Some(ch.to_string()),
    }
}

/// What `process_key`'s non-eaten branch does with a key. Pure decision
/// core (the `vk_packet_wchar` seam pattern): the OS/COM-coupled plumbing
/// stays in `process_key`; this table is pinned by tests (#179). Zero
/// runtime change — same conditions, same order, same actions as the
/// inline branch it replaced. Modifier-blind by design: the Ctrl/Alt/Win
/// held-state is decided upstream in `eat_key`'s modifier gate (those keys
/// arrive here non-eaten); only the key's own VK matters here.
#[derive(Debug, PartialEq, Eq)]
enum NonEatenAction {
    /// Finalize the in-flight word, THEN let the key reach the app
    /// (pfEaten = 0): space/enter/punctuation while composing, and — #179
    /// ruling (2026-11-20, deliberate divergence from classic's
    /// clsE2BCharBased.pas:1384-1390 ride-through) — Ctrl/Alt/Win-modified
    /// app-shortcut keys ("finish the word, then copy").
    CommitBeforePassThrough,
    /// Bare modifier keydown (Shift/Ctrl/Alt/Win/...): never ends the word.
    BareModifierPassThrough,
    /// UILess integrated element owns the key (Up/Down/Esc/Enter) — no
    /// commit, no dismiss (the element's OnKeyDown drives selection).
    ElementOwns,
    /// Not composing, strip predicting, non-modifier key: dismiss the
    /// prediction strip so the next letter starts fresh.
    DismissPredictions,
    /// Nothing to do.
    PassThrough,
}

/// #132: Enter picks a prediction only from a strip the user navigated to;
/// a passive strip (entered by a Space commit, default row) releases Enter
/// so chat-send/newline keep their meaning.
pub(crate) fn predicting_enter_picks(predicting: bool, manually_selected: bool) -> bool {
    predicting && manually_selected
}

fn non_eaten_key_action(
    composing: bool,
    predicting: bool,
    vk: u32,
    uiless_active: bool,
    integrated_style: bool,
) -> NonEatenAction {
    if composing {
        if is_modifier_vk(vk) {
            // The key's own identity is a bare modifier (Shift/Ctrl/Alt/Win
            // keydown): it never ends the word — same no-op the inline branch
            // took (the Ctrl/Alt/Win HELD-state is decided upstream in
            // `eat_key`; see the enum doc).
            NonEatenAction::BareModifierPassThrough
        } else if uiless_active
            && integrated_style
            && matches!(vk, VK_UP | VK_DOWN | VK_ESCAPE | VK_RETURN)
        {
            NonEatenAction::ElementOwns
        } else {
            NonEatenAction::CommitBeforePassThrough
        }
    } else if predicting && !is_modifier_vk(vk) {
        NonEatenAction::DismissPredictions
    } else {
        NonEatenAction::PassThrough
    }
}

/// Delphi `IsTrueShift` (KeyboardFunctions.pas): physical Shift is down. Uses
/// `GetKeyState` with L/R shift because `GetKeyState(VK_SHIFT)` alone is
/// unreliable in TSF key-event callbacks.
fn shift_pressed() -> bool {
    // SAFETY: pointerless Win32 thread/state query; nothing to violate.
    unsafe {
        (GetKeyState(0x10) as u16) & 0x8000 != 0 // VK_SHIFT
            || (GetKeyState(0xA0) as u16) & 0x8000 != 0 // VK_LSHIFT
            || (GetKeyState(0xA1) as u16) & 0x8000 != 0 // VK_RSHIFT
    }
}

/// Delphi `IsKeyToggledOn(VK_CAPITAL)`: CapsLock toggled on (low-order bit of
/// `GetKeyState`).
fn capslock_on() -> bool {
    // SAFETY: pointerless Win32 thread/state query; nothing to violate.
    unsafe { (GetKeyState(0x14) as u16) & 0x0001 != 0 }
}

/// Delphi `IsLogicalShift = IsTrueShift xor IsKeyToggledOn(VK_CAPITAL)`: the
/// shift state that governs letter case.
fn logical_shift_pressed() -> bool {
    // #136 test seam: GetKeyState reflects the machine's real Shift/CapsLock
    // state, so a suite run with Caps Lock on flips letter case. Tests force
    // the answer; compiled out of non-test builds.
    #[cfg(test)]
    if let Some(forced) = LOGICAL_SHIFT_OVERRIDE.with(|c| c.get()) {
        return forced;
    }
    shift_pressed() ^ capslock_on()
}

/// Whether `vk` uses CapsLock-aware (logical) shift. Per Avro's
/// `MyProcessVKeyDown`, letters A–Z use `IsLogicalShift`; the digit row, OEM
/// keys, and numpad use raw `IsTrueShift`.
fn uses_logical_shift(vk: u32) -> bool {
    (0x41..=0x5A).contains(&vk)
}

/// Map a virtual-key code to the character it produces on a US QWERTY layout
/// (Avro phonetic is designed around this layout). Used both for the engine
/// gate (`is_key_needed`) and `translate`.
pub(crate) fn vk_to_char(vk: u32) -> char {
    // Match Avro's IsLogicalShift-vs-IsTrueShift split so CapsLock affects
    // letters exactly as in Avro (and only letters).
    let shifted = if uses_logical_shift(vk) {
        logical_shift_pressed()
    } else {
        shift_pressed()
    };
    vk_to_char_with_shift(vk, shifted)
}

/// Decode the character a VK_PACKET keystroke carries. Software keyboards
/// (OSK/TabTip) and SendInput(KEYEVENTF_UNICODE) deliver text as VK_PACKET
/// with the UTF-16 code unit in the scan-code field of LPARAM (weasel
/// KeyEventSink reads the same field). Returns '\0' when the unit is not a
/// standalone BMP char (surrogates need the pending-pair dance — classic
/// Avro never composed those either).
pub(crate) fn vk_packet_wchar(lparam: isize) -> char {
    let unit = ((lparam as usize) >> 16) & 0xFFFF;
    char::from_u32(unit as u32).unwrap_or('\0')
}

/// True if a claimed key has no character to commit and must be swallowed
/// (eaten, no edit session): VK_INSERT and VK_SEPARATOR are claimed by the
/// engine gate (matching Avro's "Block := True") but map to '\0' here —
/// committing them would insert a literal NUL.
fn swallow_key(vk: u32) -> bool {
    vk_to_char_with_shift(vk, false) == '\0'
}

/// Shift-invariant core of [`vk_to_char`], unit-testable without the OS.
fn vk_to_char_with_shift(vk: u32, shifted: bool) -> char {
    match vk {
        0x41..=0x5A => {
            let c = (b'a' + (vk - 0x41) as u8) as char;
            if shifted {
                c.to_ascii_uppercase()
            } else {
                c
            }
        }
        0x30..=0x39 => {
            // US QWERTY: unshifted = digits, shifted = the symbol row. Avro's
            // chandrabindu (`^` = Shift+6) and taka (`$` = Shift+4) rules live
            // here, so the shifted symbol must reach the parser.
            if shifted {
                match vk {
                    0x30 => ')',
                    0x31 => '!',
                    0x32 => '@',
                    0x33 => '#',
                    0x34 => '$',
                    0x35 => '%',
                    0x36 => '^',
                    0x37 => '&',
                    0x38 => '*',
                    0x39 => '(',
                    _ => '\0',
                }
            } else {
                (b'0' + (vk - 0x30) as u8) as char
            }
        }
        0x60..=0x69 => (b'0' + (vk - 0x60) as u8) as char, // numpad 0-9
        0x6A => '*',
        0x6B => '+',
        0x6D => '-',
        0x6E => '.',
        0x6F => '/',
        0xBA => {
            if shifted {
                ':'
            } else {
                ';'
            }
        }
        0xBB => {
            if shifted {
                '+'
            } else {
                '='
            }
        }
        0xBC => {
            if shifted {
                '<'
            } else {
                ','
            }
        }
        0xBD => {
            if shifted {
                '_'
            } else {
                '-'
            }
        }
        0xBE => {
            if shifted {
                '>'
            } else {
                '.'
            }
        }
        0xBF => {
            if shifted {
                '?'
            } else {
                '/'
            }
        }
        0xC0 => {
            if shifted {
                '~'
            } else {
                '`'
            }
        }
        0xDB => {
            if shifted {
                '{'
            } else {
                '['
            }
        }
        0xDC => {
            if shifted {
                '|'
            } else {
                '\\'
            }
        }
        0xDD => {
            if shifted {
                '}'
            } else {
                ']'
            }
        }
        0xDE => {
            if shifted {
                '"'
            } else {
                '\''
            }
        }
        _ => '\0',
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use avro_keyboard_parser::EngineOptions;

    #[test]
    fn vk_to_char_letters_and_digits() {
        assert_eq!(vk_to_char_with_shift(0x41, false), 'a');
        assert_eq!(vk_to_char_with_shift(0x41, true), 'A');
        assert_eq!(vk_to_char_with_shift(0x5A, false), 'z');
        assert_eq!(vk_to_char_with_shift(0x30, false), '0');
        assert_eq!(vk_to_char_with_shift(0x39, false), '9');
    }

    // #163: the caption row follows the "Latin preview while typing"
    // setting. Before the fix it was inverted (shown exactly when the
    // setting was OFF).
    #[test]
    fn latin_caption_follows_the_latin_preedit_setting() {
        let candidates = vec!["আমি".to_string(), "আমার".to_string()];
        assert_eq!(
            latin_caption(CaptionInput {
                predicting: false,
                latin_preedit: false,
                buffer: "ami",
                candidates: &candidates,
            }),
            None
        );
        assert_eq!(
            latin_caption(CaptionInput {
                predicting: false,
                latin_preedit: true,
                buffer: "ami",
                candidates: &candidates,
            }),
            Some("ami")
        );
    }

    // #163: on the normal path Engine::compose appends the raw English as the
    // last candidate row, so a caption equal to any row would render the
    // buffer twice.
    #[test]
    fn latin_caption_hides_a_buffer_already_shown_as_a_candidate_row() {
        let candidates = vec!["আমি".to_string(), "ami".to_string()];
        assert_eq!(
            latin_caption(CaptionInput {
                predicting: false,
                latin_preedit: true,
                buffer: "ami",
                candidates: &candidates,
            }),
            None
        );
        // A buffer no row shows still gets its caption.
        assert_eq!(
            latin_caption(CaptionInput {
                predicting: false,
                latin_preedit: true,
                buffer: "amix",
                candidates: &candidates,
            }),
            Some("amix")
        );
    }

    // #163: predicting keeps the pre-existing rule - no caption row.
    #[test]
    fn latin_caption_is_none_while_predicting() {
        let candidates = vec!["আমি".to_string()];
        assert_eq!(
            latin_caption(CaptionInput {
                predicting: true,
                latin_preedit: false,
                buffer: "ami",
                candidates: &candidates,
            }),
            None
        );
        assert_eq!(
            latin_caption(CaptionInput {
                predicting: true,
                latin_preedit: true,
                buffer: "ami",
                candidates: &candidates,
            }),
            None
        );
    }

    // #163 NIT: an empty buffer must not reserve caption height.
    #[test]
    fn latin_caption_is_none_for_an_empty_buffer() {
        assert_eq!(
            latin_caption(CaptionInput {
                predicting: false,
                latin_preedit: true,
                buffer: "",
                candidates: &[],
            }),
            None
        );
    }

    // #163 review SHOULD: the seam tests above pin `latin_caption` itself, not
    // that the call site feeds it the LIVE setting. This one drives a real
    // TextService (constructed, never TSF-activated) with a bare engine:
    // show_prev_window OFF keeps the compose list at [t1, t2] - the one path
    // where an ON caption can still appear, since the normal path already
    // appends the raw English row that the dedupe hides.
    #[test]
    fn caption_at_the_call_site_follows_the_live_latin_preedit_setting() {
        let svc =
            TextService::with_autocorrect(avro_keyboard_parser::Autocorrect::empty()).into_object();
        let mut engine = Engine::new(EngineOptions {
            show_prev_window: false,
            ..Default::default()
        });
        for ch in "ami".chars() {
            engine.translate(ch);
        }
        *svc.engine.borrow_mut() = engine;
        let buffer = svc.engine.borrow().buffer().to_string();
        assert!(
            !buffer.is_empty(),
            "the wiring test needs a composing buffer"
        );
        assert!(
            !svc.engine
                .borrow()
                .last_candidates()
                .iter()
                .any(|c| c == &buffer),
            "the fixture must not trip the duplicate-row guard"
        );
        // OFF: no caption - unless this machine configures an advanced-host
        // override, which latin_preedit() ORs in.
        svc.latin_preedit.set(false);
        assert_eq!(svc.caption(false).is_some(), latin_preedit_host_override());
        // ON: the buffer is the caption - the wiring under test.
        svc.latin_preedit.set(true);
        assert_eq!(svc.caption(false), Some(buffer));
        // Predicting keeps its own window content: no caption.
        assert_eq!(svc.caption(true), None);
    }

    // #136: the real vk_to_char path reads the machine's Shift/CapsLock
    // state; the override must fully decide letter case so tests are
    // hermetic on a Caps Lock machine.
    #[test]
    fn logical_shift_override_decides_letter_case() {
        LOGICAL_SHIFT_OVERRIDE.with(|c| c.set(Some(true)));
        assert_eq!(vk_to_char(0x41), 'A');
        LOGICAL_SHIFT_OVERRIDE.with(|c| c.set(Some(false)));
        assert_eq!(vk_to_char(0x41), 'a');
        LOGICAL_SHIFT_OVERRIDE.with(|c| c.set(None));
    }

    // #140 review SHOULD: the openclose sink is advised BEFORE the forced
    // SetValue (a sink advised after it misses the 0 -> 1 change and the
    // mirror stays `closed` forever), and a FAILED write must not adopt
    // `open` in the mirror (that would eat keys while the host reports the
    // compartment closed). Mutating the helper to force-first, or to return
    // `true` unconditionally, turns this red.
    #[test]
    fn openclose_advises_before_forcing_and_keeps_initial_on_write_failure() {
        let order = std::cell::RefCell::new(Vec::new());
        let adopted = advise_then_force_open(
            || order.borrow_mut().push("advise"),
            || {
                order.borrow_mut().push("force");
                true
            },
            false,
        );
        assert_eq!(*order.borrow(), vec!["advise", "force"]);
        assert!(adopted);
        // Failed write: keep what the compartment reported initially.
        assert!(!advise_then_force_open(|| {}, || false, false));
        assert!(advise_then_force_open(|| {}, || false, true));
        // Successful write: the forced value wins even from closed.
        assert!(advise_then_force_open(|| {}, || true, false));
    }

    // #165 review: forcing Bangla must be an idempotent SET with an honest
    // verdict - a successful SetValue alone is not proof (the compartment can
    // accept the call and keep its value), and an already-Bangla compartment
    // counts as success even when the write itself was refused.
    #[test]
    fn openclose_verdict_prefers_the_read_back_over_the_write() {
        assert!(openclose_took(true, Some(true), true));
        assert!(!openclose_took(true, Some(false), true)); // silently refused
        assert!(openclose_took(false, Some(true), true)); // already there
        assert!(!openclose_took(false, Some(false), true));
        assert!(openclose_took(true, None, true)); // unreadable: trust write
        assert!(!openclose_took(false, None, true));
    }

    #[test]
    fn vk_to_char_oem_period() {
        assert_eq!(vk_to_char_with_shift(0xBE, false), '.');
        assert_eq!(vk_to_char_with_shift(0xDC, true), '|'); // pipe -> danda source
    }

    // #133 VK_PACKET: the char rides in the LPARAM scan field (weasel
    // KeyEventSink reads the same bits). The decoder is the red-first seam —
    // it did not exist before the fix, and eat_key/routing consume it.
    #[test]
    fn vk_packet_wchar_decodes_the_scan_field() {
        // 'a' (0x61) in bits 16-23: a plain OSK/SendInput letter tap.
        assert_eq!(vk_packet_wchar(0x61 << 16), 'a');
        // Shifted 'A' (0x41): same field, different unit.
        assert_eq!(vk_packet_wchar(0x41 << 16), 'A');
        // Digit '1' from the on-screen keyboard.
        assert_eq!(vk_packet_wchar(0x31 << 16), '1');
    }

    #[test]
    fn vk_packet_wchar_rejects_non_chars() {
        // Surrogate half (0xD800): no standalone char — must give '\0' so the
        // routing arm skips it (classic never composed surrogate halves).
        assert_eq!(vk_packet_wchar(0xD800 << 16), '\0');
        // Empty scan field: nothing to say.
        assert_eq!(vk_packet_wchar(0), '\0');
    }

    #[test]
    fn vk_packet_engine_gate_eats_printable_only() {
        // Engine contract (engine.rs is_key_needed VK_PACKET arms): printable
        // ASCII 0x21..=0x7E is claimed, space (0x20) and control chars are
        // not — decode must feed exactly this wchar to the gate.
        let e = Engine::new(EngineOptions::default());
        assert!(e.is_key_needed(avro_keyboard_parser::engine::vk::VK_PACKET, 'a', false));
        assert!(!e.is_key_needed(avro_keyboard_parser::engine::vk::VK_PACKET, ' ', false));
        assert!(!e.is_key_needed(avro_keyboard_parser::engine::vk::VK_PACKET, '\0', false));
    }

    // #36 LENS 4 finding 1 decision table: dedup ONLY the Word-2010
    // duplicate-callback shape. A VK_PACKET, an auto-repeat, an expired
    // entry, or a different VK must always be processed.
    #[test]
    fn test_key_duplicate_only_matches_a_fresh_same_vk_event() {
        use std::time::Duration;
        let fresh = Some(Duration::from_millis(1));
        let auto_repeat = 1 << 30;
        // Word 2010 double call: same VK, fresh, no repeat bit -> duplicate.
        assert!(TextService_Impl::test_key_duplicate(0x41, fresh, 0x41, 1));
        // VK_PACKET is never a duplicate: every OSK/SendInput packet is a
        // distinct character, so two identical taps must both be processed.
        assert!(!TextService_Impl::test_key_duplicate(
            0xE7,
            fresh,
            0xE7,
            ('a' as isize) << 16
        ));
        // Auto-repeat (previous key state set) is a new key event.
        assert!(!TextService_Impl::test_key_duplicate(
            0x41,
            fresh,
            0x41,
            auto_repeat
        ));
        // The entry expired: process the key rather than swallow it.
        assert!(!TextService_Impl::test_key_duplicate(
            0x41,
            Some(TextService_Impl::TEST_KEY_DEDUP_WINDOW + Duration::from_millis(1)),
            0x41,
            1
        ));
        // No recorded timestamp (cleared/never set) is not a duplicate.
        assert!(!TextService_Impl::test_key_duplicate(0x41, None, 0x41, 1));
        // A different VK invalidates the entry.
        assert!(!TextService_Impl::test_key_duplicate(0x41, fresh, 0x42, 1));
        // Nothing pending.
        assert!(!TextService_Impl::test_key_duplicate(0, fresh, 0, 1));
    }

    #[test]
    fn letters_use_logical_shift_others_use_raw() {
        // Avro (KeyboardFunctions.pas + clsE2BCharBased.MyProcessVKeyDown):
        // A-Z use IsLogicalShift (CapsLock-aware); digits/OEM/numpad use raw
        // IsTrueShift. CapsLock must flip letters but NOT the digit row.
        assert!(uses_logical_shift(0x41)); // 'A'
        assert!(uses_logical_shift(0x5A)); // 'Z'
        assert!(!uses_logical_shift(0x30)); // digit row
        assert!(!uses_logical_shift(0x39));
        assert!(!uses_logical_shift(0xBE)); // OEM_PERIOD
        assert!(!uses_logical_shift(0xDC)); // OEM_5 (pipe)
        assert!(!uses_logical_shift(0x60)); // numpad
    }

    #[test]
    fn numpad_maps_to_digits() {
        assert_eq!(vk_to_char_with_shift(0x60, false), '0');
        assert_eq!(vk_to_char_with_shift(0x69, false), '9');
    }

    #[test]
    fn shifted_digit_row_maps_to_symbols() {
        // Chandrabindu (^ = Shift+6) and taka ($ = Shift+4) must reach the
        // parser; the rest of the shifted digit row passes through as literals.
        assert_eq!(vk_to_char_with_shift(0x36, true), '^');
        assert_eq!(vk_to_char_with_shift(0x34, true), '$');
        assert_eq!(vk_to_char_with_shift(0x31, true), '!');
        assert_eq!(vk_to_char_with_shift(0x30, true), ')');
        assert_eq!(vk_to_char_with_shift(0x36, false), '6');
    }

    #[test]
    fn engine_translates_ami() {
        let mut e = Engine::new(EngineOptions::default());
        assert_eq!(e.translate('a'), "আ");
        assert_eq!(e.translate('m'), "আম");
        assert_eq!(e.translate('i'), "আমি");
    }

    // #133 fix 4: the KEYBOARD_DISABLED compartment flip (host-set at
    // runtime for password/secure surfaces) must END the in-flight word
    // and suppress claims until re-enabled. The compartment READ itself
    // needs live TSF; the flip handler takes the decoded VARIANT value —
    // this test pins its decision table (red-first seam).
    #[test]
    fn keyboard_disabled_flip_ends_word_and_suppresses_keys() {
        // The sink methods live on the generated Impl wrapper.
        let svc =
            TextService::with_autocorrect(avro_keyboard_parser::Autocorrect::empty()).into_object();
        // In-flight word (engine buffer non-empty).
        svc.engine.borrow_mut().translate('a');
        assert!(svc.is_composing());
        assert!(!svc.keyboard_disabled(), "unset compartment = normal");
        // Host flips KEYBOARD_DISABLED on: word ends (Avro keeps the text),
        // keys are suppressed, no toast.
        svc.on_keyboard_disabled_change(Some(1));
        assert!(svc.keyboard_disabled());
        assert!(
            !svc.is_composing(),
            "the flip must end the in-flight composition"
        );
        assert_eq!(
            svc.eat_key(0x41, 'a'),
            BOOL(0),
            "a disabled keyboard claims nothing"
        );
        // Re-enable: state clears; the normal gate decides claims again.
        svc.on_keyboard_disabled_change(Some(0));
        assert!(!svc.keyboard_disabled());
        // Unset compartment is NOT a disable (fail-open on missing value).
        svc.on_keyboard_disabled_change(Some(1));
        svc.on_keyboard_disabled_change(None);
        assert!(!svc.keyboard_disabled());
    }

    #[test]
    fn thread_flags_formatter_names_sdk_bits() {
        // Expectations are the windows-crate constant VALUES (the SDK
        // contract), not our output.
        assert!(describe_thread_flags(0).contains("none"));
        assert!(describe_thread_flags(TF_TMF_IMMERSIVEMODE).contains("IMMERSIVE"));
        assert!(describe_thread_flags(TF_TMF_UIELEMENTENABLEDONLY).contains("UIELEMENTONLY"));
        assert!(describe_thread_flags(TF_TMF_CONSOLE).contains("CONSOLE"));
        let both = describe_thread_flags(TF_TMF_IMMERSIVEMODE | TF_TMF_UIELEMENTENABLEDONLY);
        assert!(both.contains("IMMERSIVE") && both.contains("UIELEMENTONLY"));
        // Unknown bits survive as hex (never silently dropped).
        assert!(describe_thread_flags(0x0800_0000).contains("0x08000000"));
    }

    #[test]
    fn claimed_unmapped_keys_are_swallowed_not_nul() {
        // VK_INSERT (0x2D) and VK_SEPARATOR (0x6C) are claimed by the gate
        // but produce no character — committing them would type a literal
        // NUL. They must be swallowed (eaten, no commit).
        assert!(swallow_key(0x2D));
        assert!(swallow_key(0x6C));
        assert!(!swallow_key(0x41)); // 'A' types a char
        assert_eq!(vk_to_char_with_shift(0x2D, false), '\0');
        assert_eq!(vk_to_char_with_shift(0x6C, false), '\0');
    }

    mod layout_sink_tests {
        use super::*;
        use std::cell::RefCell;
        use std::mem::ManuallyDrop;
        use std::rc::Rc;
        use windows::core::{ComObjectInner, HRESULT, PWSTR};
        use windows::Win32::Foundation::{E_NOTIMPL, E_POINTER, E_UNEXPECTED, RECT};
        use windows::Win32::System::Com::IDataObject;
        use windows::Win32::UI::TextServices::{
            IEnumTfContextViews, IEnumTfContexts, IEnumTfProperties, ITfComposition,
            ITfComposition_Impl, ITfContextView, ITfContextView_Impl, ITfDocumentMgr,
            ITfDocumentMgr_Impl, ITfKeyEventSink, ITfProperty, ITfRange, ITfRangeBackup,
            ITfRange_Impl, ITfReadOnlyProperty, ITfSource, ITfSource_Impl, ITfTextEditSink,
            ITfTextInputProcessor, ITfTextInputProcessorEx, ITfTextLayoutSink, ITfThreadFocusSink,
            ITfThreadMgrEventSink, TfAnchor, TfGravity, TfShiftDir, TF_HALTCOND, TS_STATUS,
        };

        #[derive(Default)]
        struct SinkState {
            advised: RefCell<Option<(GUID, windows::core::IUnknown, u32)>>,
            /// Every IID advised on THIS context (the single `advised` slot
            /// keeps only the last) - lets a test assert that both document
            /// sinks were advised.
            advised_log: RefCell<Vec<GUID>>,
            requests: RefCell<Vec<(u32, TF_CONTEXT_EDIT_CONTEXT_FLAGS)>>,
            /// #36 LENS 4 finding 2: hold edit sessions instead of running
            /// them (models the queued TF_ES_ASYNC grant that can arrive
            /// after Deactivate). The same session object is re-requested by
            /// the sync->async fallback, so only the latest is kept.
            queue_sessions: Cell<bool>,
            queued: RefCell<Option<ITfEditSession>>,
            /// #24 probe answers: the session is refused outright.
            refuse_session: Cell<bool>,
            /// #24 probe answers: no focused selection range.
            no_selection: Cell<bool>,
            /// #24 probe answers: the READWRITE request hits a read-only
            /// document, so phrSession is TS_E_READONLY and the session
            /// never runs (MSDN RequestEditSession).
            readonly_session: Cell<bool>,
        }

        #[implement(ITfContext, ITfSource)]
        struct TestContext {
            state: Rc<SinkState>,
        }

        impl ITfContext_Impl for TestContext_Impl {
            fn RequestEditSession(
                &self,
                tid: u32,
                pes: windows::core::Ref<ITfEditSession>,
                dwflags: TF_CONTEXT_EDIT_CONTEXT_FLAGS,
            ) -> windows::core::Result<HRESULT> {
                self.state.requests.borrow_mut().push((tid, dwflags));
                if self.state.refuse_session.get() {
                    return Err(windows::core::Error::from(E_UNEXPECTED));
                }
                if self.state.queue_sessions.get() {
                    if let Ok(session) = pes.ok() {
                        *self.state.queued.borrow_mut() = Some(session.clone());
                    }
                    return Ok(HRESULT(0));
                }
                if self.state.readonly_session.get() {
                    // A READWRITE request on a read-only document: TSF
                    // reports TS_E_READONLY in phrSession and does NOT run
                    // the session (MSDN RequestEditSession / the reviewer's
                    // short-circuit finding).
                    return Ok(windows::Win32::UI::TextServices::TS_E_READONLY);
                }
                if let Ok(session) = pes.ok() {
                    // SAFETY: fake in-crate host granting a synchronous edit
                    // cookie (7) to the session it just received.
                    unsafe { session.DoEditSession(7)? }
                }
                Ok(HRESULT(0))
            }
            fn InWriteSession(&self, _tid: u32) -> windows::core::Result<BOOL> {
                // The production probe no longer consults this (read-only is
                // signalled by TS_E_READONLY in phrSession); kept only to
                // satisfy the interface, answering "no write lock".
                Ok(BOOL(0))
            }
            #[allow(clippy::too_many_arguments)]
            fn GetSelection(
                &self,
                _ec: u32,
                _ulindex: u32,
                _ulcount: u32,
                pselection: *mut TF_SELECTION,
                pcfetched: *mut u32,
            ) -> windows::core::Result<()> {
                unsafe {
                    if self.state.no_selection.get() {
                        *pcfetched = 0;
                        return Ok(());
                    }
                    let range = TestRange {
                        text: RefCell::new(String::new()),
                        sets: Rc::new(RefCell::new(Vec::new())),
                    }
                    .into_object()
                    .to_interface();
                    *pselection = TF_SELECTION {
                        range: ManuallyDrop::new(Some(range)),
                        style: TF_SELECTIONSTYLE {
                            ase: TF_AE_NONE,
                            fInterimChar: BOOL(0),
                        },
                    };
                    *pcfetched = 1;
                }
                Ok(())
            }
            fn SetSelection(
                &self,
                _ec: u32,
                _ulcount: u32,
                _pselection: *const TF_SELECTION,
            ) -> windows::core::Result<()> {
                Ok(())
            }
            fn GetStart(&self, _ec: u32) -> windows::core::Result<ITfRange> {
                Err(windows::core::Error::from(E_NOTIMPL))
            }
            fn GetEnd(&self, _ec: u32) -> windows::core::Result<ITfRange> {
                Err(windows::core::Error::from(E_NOTIMPL))
            }
            fn GetActiveView(&self) -> windows::core::Result<ITfContextView> {
                Ok(TestView.into_object().to_interface())
            }
            fn EnumViews(&self) -> windows::core::Result<IEnumTfContextViews> {
                Err(windows::core::Error::from(E_NOTIMPL))
            }
            fn GetStatus(&self) -> windows::core::Result<TS_STATUS> {
                Ok(TS_STATUS::default())
            }
            fn GetProperty(&self, _guidprop: *const GUID) -> windows::core::Result<ITfProperty> {
                Err(windows::core::Error::from(E_NOTIMPL))
            }
            fn GetAppProperty(
                &self,
                _guidprop: *const GUID,
            ) -> windows::core::Result<ITfReadOnlyProperty> {
                Err(windows::core::Error::from(E_NOTIMPL))
            }
            fn TrackProperties(
                &self,
                _prgprop: *const *const GUID,
                _cprop: u32,
                _prgappprop: *const *const GUID,
                _cappprop: u32,
            ) -> windows::core::Result<ITfReadOnlyProperty> {
                Err(windows::core::Error::from(E_NOTIMPL))
            }
            fn EnumProperties(&self) -> windows::core::Result<IEnumTfProperties> {
                Err(windows::core::Error::from(E_NOTIMPL))
            }
            fn GetDocumentMgr(&self) -> windows::core::Result<ITfDocumentMgr> {
                Err(windows::core::Error::from(E_NOTIMPL))
            }
            fn CreateRangeBackup(
                &self,
                _ec: u32,
                _prange: windows::core::Ref<ITfRange>,
            ) -> windows::core::Result<ITfRangeBackup> {
                Err(windows::core::Error::from(E_NOTIMPL))
            }
        }

        impl ITfSource_Impl for TestContext_Impl {
            fn AdviseSink(
                &self,
                riid: *const GUID,
                punk: windows::core::Ref<windows::core::IUnknown>,
            ) -> windows::core::Result<u32> {
                let guid = unsafe { *riid };
                let cookie = 4242;
                let unk = punk
                    .cloned()
                    .ok_or_else(|| windows::core::Error::from(E_POINTER))?;
                self.state.advised_log.borrow_mut().push(guid);
                *self.state.advised.borrow_mut() = Some((guid, unk, cookie));
                Ok(cookie)
            }
            fn UnadviseSink(&self, dwcookie: u32) -> windows::core::Result<()> {
                let matches = self
                    .state
                    .advised
                    .borrow()
                    .as_ref()
                    .is_some_and(|(_, _, c)| *c == dwcookie);
                if matches {
                    *self.state.advised.borrow_mut() = None;
                }
                Ok(())
            }
        }

        #[implement(ITfDocumentMgr)]
        struct TestDocMgr {
            top: ITfContext,
        }

        impl ITfDocumentMgr_Impl for TestDocMgr_Impl {
            fn CreateContext(
                &self,
                _tidowner: u32,
                _dwflags: u32,
                _punk: windows::core::Ref<windows::core::IUnknown>,
                _ppic: windows::core::OutRef<ITfContext>,
                _pectextstore: *mut u32,
            ) -> windows::core::Result<()> {
                Err(windows::core::Error::from(E_NOTIMPL))
            }
            fn Push(&self, _pic: windows::core::Ref<ITfContext>) -> windows::core::Result<()> {
                Ok(())
            }
            fn Pop(&self, _dwflags: u32) -> windows::core::Result<()> {
                Ok(())
            }
            fn GetTop(&self) -> windows::core::Result<ITfContext> {
                Ok(self.top.clone())
            }
            fn GetBase(&self) -> windows::core::Result<ITfContext> {
                Ok(self.top.clone())
            }
            fn EnumContexts(&self) -> windows::core::Result<IEnumTfContexts> {
                Err(windows::core::Error::from(E_NOTIMPL))
            }
        }

        #[implement(ITfContextView)]
        struct TestView;

        impl ITfContextView_Impl for TestView_Impl {
            fn GetRangeFromPoint(
                &self,
                _ec: u32,
                _ppt: *const windows::Win32::Foundation::POINT,
                _dwflags: u32,
            ) -> windows::core::Result<ITfRange> {
                Err(windows::core::Error::from(E_NOTIMPL))
            }
            fn GetTextExt(
                &self,
                _ec: u32,
                _prange: windows::core::Ref<ITfRange>,
                prc: *mut RECT,
                _pfclipped: *mut BOOL,
            ) -> windows::core::Result<()> {
                unsafe {
                    *prc = RECT {
                        left: 100,
                        top: 200,
                        right: 140,
                        bottom: 220,
                    };
                }
                Ok(())
            }
            fn GetScreenExt(&self) -> windows::core::Result<RECT> {
                Ok(RECT::default())
            }
            fn GetWnd(&self) -> windows::core::Result<windows::Win32::Foundation::HWND> {
                Ok(windows::Win32::Foundation::HWND::default())
            }
        }

        /// Text-backed fake range (same shape as the reconversion tests'
        /// TestRange): GetText answers from the RefCell so a test can pin
        /// range-text-dependent session behavior (#197 TOCTOU re-verify).
        #[implement(ITfRange)]
        struct TestRange {
            text: RefCell<String>,
            /// #131: every SetText decoded, for commit-separator assertions.
            sets: Rc<RefCell<Vec<String>>>,
        }

        #[allow(clippy::too_many_arguments)]
        impl ITfRange_Impl for TestRange_Impl {
            fn GetText(
                &self,
                _ec: u32,
                _dwflags: u32,
                pchtext: PWSTR,
                cchmax: u32,
                pcch: *mut u32,
            ) -> windows::core::Result<()> {
                let units: Vec<u16> = self.text.borrow().encode_utf16().collect();
                let n = (units.len() as u32).min(cchmax.saturating_sub(1)) as usize;
                // SAFETY: fake range backed by our own Vec; n <= cchmax - 1 and the caller's buffer is valid for that many UTF-16 units.
                unsafe {
                    if !pchtext.is_null() && n > 0 {
                        std::ptr::copy_nonoverlapping(units.as_ptr(), pchtext.0, n);
                    }
                    if !pcch.is_null() {
                        *pcch = n as u32;
                    }
                }
                Ok(())
            }
            fn SetText(
                &self,
                _ec: u32,
                _dwflags: u32,
                pchtext: &windows::core::PCWSTR,
                cch: i32,
            ) -> windows::core::Result<()> {
                // #131: record instead of E_NOTIMPL so commit-separator
                // tests can pin the sealed text (word + separator).
                if cch > 0 && !pchtext.0.is_null() {
                    // SAFETY: the caller (windows binding over a Vec<u16>) guarantees cch valid units at pchtext.
                    let units = unsafe { std::slice::from_raw_parts(pchtext.0, cch as usize) };
                    let decoded = String::from_utf16_lossy(units);
                    *self.text.borrow_mut() = decoded.clone();
                    self.sets.borrow_mut().push(decoded);
                }
                Ok(())
            }
            fn GetFormattedText(&self, _ec: u32) -> windows::core::Result<IDataObject> {
                Err(windows::core::Error::from(E_NOTIMPL))
            }
            fn GetEmbedded(
                &self,
                _ec: u32,
                _rguidservice: *const GUID,
                _riid: *const GUID,
            ) -> windows::core::Result<windows::core::IUnknown> {
                Err(windows::core::Error::from(E_NOTIMPL))
            }
            fn InsertEmbedded(
                &self,
                _ec: u32,
                _dwflags: u32,
                _pdataobject: windows::core::Ref<IDataObject>,
            ) -> windows::core::Result<()> {
                Err(windows::core::Error::from(E_NOTIMPL))
            }
            fn ShiftStart(
                &self,
                _ec: u32,
                _cchreq: i32,
                _pcch: *mut i32,
                _phalt: *const TF_HALTCOND,
            ) -> windows::core::Result<()> {
                Err(windows::core::Error::from(E_NOTIMPL))
            }
            fn ShiftEnd(
                &self,
                _ec: u32,
                _cchreq: i32,
                _pcch: *mut i32,
                _phalt: *const TF_HALTCOND,
            ) -> windows::core::Result<()> {
                Err(windows::core::Error::from(E_NOTIMPL))
            }
            fn ShiftStartToRange(
                &self,
                _ec: u32,
                _prange: windows::core::Ref<ITfRange>,
                _apos: TfAnchor,
            ) -> windows::core::Result<()> {
                Err(windows::core::Error::from(E_NOTIMPL))
            }
            fn ShiftEndToRange(
                &self,
                _ec: u32,
                _prange: windows::core::Ref<ITfRange>,
                _apos: TfAnchor,
            ) -> windows::core::Result<()> {
                Err(windows::core::Error::from(E_NOTIMPL))
            }
            fn ShiftStartRegion(&self, _ec: u32, _dir: TfShiftDir) -> windows::core::Result<BOOL> {
                Err(windows::core::Error::from(E_NOTIMPL))
            }
            fn ShiftEndRegion(&self, _ec: u32, _dir: TfShiftDir) -> windows::core::Result<BOOL> {
                Err(windows::core::Error::from(E_NOTIMPL))
            }
            fn IsEmpty(&self, _ec: u32) -> windows::core::Result<BOOL> {
                Ok(BOOL(1))
            }
            fn Collapse(&self, _ec: u32, _apos: TfAnchor) -> windows::core::Result<()> {
                Ok(())
            }
            fn IsEqualStart(
                &self,
                _ec: u32,
                _pwith: windows::core::Ref<ITfRange>,
                _apos: TfAnchor,
            ) -> windows::core::Result<BOOL> {
                Err(windows::core::Error::from(E_NOTIMPL))
            }
            fn IsEqualEnd(
                &self,
                _ec: u32,
                _pwith: windows::core::Ref<ITfRange>,
                _apos: TfAnchor,
            ) -> windows::core::Result<BOOL> {
                Err(windows::core::Error::from(E_NOTIMPL))
            }
            fn CompareStart(
                &self,
                _ec: u32,
                _pwith: windows::core::Ref<ITfRange>,
                _apos: TfAnchor,
            ) -> windows::core::Result<i32> {
                Err(windows::core::Error::from(E_NOTIMPL))
            }
            fn CompareEnd(
                &self,
                _ec: u32,
                _pwith: windows::core::Ref<ITfRange>,
                _apos: TfAnchor,
            ) -> windows::core::Result<i32> {
                Err(windows::core::Error::from(E_NOTIMPL))
            }
            fn AdjustForInsert(&self, _ec: u32, _cchinsert: u32) -> windows::core::Result<BOOL> {
                Err(windows::core::Error::from(E_NOTIMPL))
            }
            fn GetGravity(
                &self,
                _pgstart: *mut TfGravity,
                _pgend: *mut TfGravity,
            ) -> windows::core::Result<()> {
                Err(windows::core::Error::from(E_NOTIMPL))
            }
            fn SetGravity(
                &self,
                _ec: u32,
                _gstart: TfGravity,
                _gend: TfGravity,
            ) -> windows::core::Result<()> {
                Err(windows::core::Error::from(E_NOTIMPL))
            }
            fn Clone(&self) -> windows::core::Result<ITfRange> {
                Ok(TestRange {
                    text: RefCell::new(self.text.borrow().clone()),
                    sets: self.sets.clone(),
                }
                .into_object()
                .to_interface())
            }
            fn GetContext(&self) -> windows::core::Result<ITfContext> {
                Err(windows::core::Error::from(E_NOTIMPL))
            }
        }

        fn test_context() -> (ITfContext, Rc<SinkState>) {
            let state = Rc::new(SinkState::default());
            let ctx: ITfContext = TestContext {
                state: state.clone(),
            }
            .into_object()
            .to_interface();
            (ctx, state)
        }

        /// #131: a recording range (its `sets` log is returned alongside)
        /// so commit tests can pin the exact SetText the commit sealed.
        fn recording_range() -> (ITfRange, Rc<RefCell<Vec<String>>>) {
            let sets = Rc::new(RefCell::new(Vec::new()));
            let range: ITfRange = TestRange {
                text: RefCell::new(String::new()),
                sets: sets.clone(),
            }
            .into_object()
            .to_interface();
            (range, sets)
        }

        #[implement(ITfComposition)]
        struct TestComposition {
            range: ITfRange,
        }

        impl ITfComposition_Impl for TestComposition_Impl {
            fn GetRange(&self) -> windows::core::Result<ITfRange> {
                Ok(self.range.clone())
            }
            fn ShiftStart(
                &self,
                _ec: u32,
                _prange: windows::core::Ref<ITfRange>,
            ) -> windows::core::Result<()> {
                Err(windows::core::Error::from(E_NOTIMPL))
            }
            fn ShiftEnd(
                &self,
                _ec: u32,
                _prange: windows::core::Ref<ITfRange>,
            ) -> windows::core::Result<()> {
                Err(windows::core::Error::from(E_NOTIMPL))
            }
            fn EndComposition(&self, _ec: u32) -> windows::core::Result<()> {
                Ok(())
            }
        }

        /// Put a fake composition over `range` on the service, so the real
        /// `commit_composition` SetText lands on the recording range.
        fn install_composition(svc: &windows::core::ComObject<TextService>, range: ITfRange) {
            let comp: ITfComposition = TestComposition { range }.into_object().to_interface();
            svc.set_composition(comp);
        }

        fn text_range(text: &str) -> ITfRange {
            TestRange {
                text: RefCell::new(text.to_string()),
                sets: Rc::new(RefCell::new(Vec::new())),
            }
            .into_object()
            .to_interface()
        }

        #[test]
        fn layout_change_gate_only_reanchors_on_change_while_composing() {
            assert_eq!(TF_LC_CREATE.0, 0);
            assert_eq!(TF_LC_CHANGE.0, 1);
            assert_eq!(TF_LC_DESTROY.0, 2);
            assert!(TextService_Impl::layout_change_needs_reanchor(
                TF_LC_CHANGE,
                true
            ));
            assert!(!TextService_Impl::layout_change_needs_reanchor(
                TF_LC_CHANGE,
                false
            ));
            assert!(!TextService_Impl::layout_change_needs_reanchor(
                TF_LC_CREATE,
                true
            ));
            assert!(!TextService_Impl::layout_change_needs_reanchor(
                TF_LC_DESTROY,
                true
            ));
        }

        #[test]
        fn thread_focus_cycle_readvises_the_layout_sink() {
            let svc = TextService::with_autocorrect(avro_keyboard_parser::Autocorrect::empty())
                .into_object();
            let (ctx, state) = test_context();
            let dim: ITfDocumentMgr = TestDocMgr { top: ctx }.into_object().to_interface();
            *svc.last_dim.borrow_mut() = Some(dim.clone());
            svc.advise_text_layout_sink(Some(&dim));
            assert!(state.advised.borrow().is_some());

            let sink: ITfThreadFocusSink = svc.to_interface();
            unsafe {
                sink.OnKillThreadFocus().unwrap();
                assert!(state.advised.borrow().is_none());
                // No document focus change between kill and restore — exactly
                // the lock-screen path that used to leave the sink dead.
                sink.OnSetThreadFocus().unwrap();
            }
            assert!(state.advised.borrow().is_some());
            assert_ne!(svc.text_layout_sink_cookie.get(), u32::MAX);
        }

        #[test]
        fn key_focus_cycle_readvises_the_layout_sink() {
            let svc = TextService::with_autocorrect(avro_keyboard_parser::Autocorrect::empty())
                .into_object();
            let (ctx, state) = test_context();
            let dim: ITfDocumentMgr = TestDocMgr { top: ctx }.into_object().to_interface();
            *svc.last_dim.borrow_mut() = Some(dim.clone());
            svc.advise_text_layout_sink(Some(&dim));

            let sink: ITfKeyEventSink = svc.to_interface();
            unsafe {
                sink.OnSetFocus(false).unwrap();
                assert!(state.advised.borrow().is_none());
                sink.OnSetFocus(true).unwrap();
            }
            assert!(state.advised.borrow().is_some());
        }

        // #36 LENS 4 finding 1: a host that delivers keys ONLY through the
        // test sink must get EVERY genuinely repeated key processed. A
        // repeated key is keydown → keyup → keydown; the Word-2010
        // double-call dedup must not answer the second keydown "eaten"
        // without process_key once the key was released in between.
        #[test]
        fn repeated_key_after_key_up_is_processed_every_time() {
            let svc = TextService::with_autocorrect(avro_keyboard_parser::Autocorrect::empty())
                .into_object();
            SESSION_GATE_OVERRIDE.with(|c| c.set(Some(true)));
            MODIFIERS_HELD_OVERRIDE.with(|c| c.set(Some(false)));
            // #136: Caps Lock / Shift must not leak in from the machine.
            LOGICAL_SHIFT_OVERRIDE.with(|c| c.set(Some(false)));
            let (ctx, _state) = test_context();
            let sink: ITfKeyEventSink = svc.to_interface();
            // Plain 'A' keydown: repeat count 1, previous state 0.
            let lparam = LPARAM(1);
            unsafe {
                assert_eq!(
                    sink.OnTestKeyDown(&ctx, WPARAM(0x41), lparam).unwrap(),
                    BOOL(1)
                );
                // The host delivers the matching key-up...
                let _ = sink.OnTestKeyUp(&ctx, WPARAM(0x41), lparam).unwrap();
                // ...so the next keydown is a NEW press, not a duplicate.
                assert_eq!(
                    sink.OnTestKeyDown(&ctx, WPARAM(0x41), lparam).unwrap(),
                    BOOL(1)
                );
            }
            assert_eq!(
                svc.engine.borrow().buffer(),
                "aa",
                "a re-pressed key must reach the engine, not be deduped"
            );
            SESSION_GATE_OVERRIDE.with(|c| c.set(None));
            MODIFIERS_HELD_OVERRIDE.with(|c| c.set(None));
            LOGICAL_SHIFT_OVERRIDE.with(|c| c.set(None));
        }

        // The other half of the dedup contract: Word 2010 calls
        // OnTestKeyDown twice for ONE physical key (no key-up in between) and
        // the second call must stay "eaten" without processing again.
        #[test]
        fn duplicate_test_key_down_without_key_up_is_deduped() {
            let svc = TextService::with_autocorrect(avro_keyboard_parser::Autocorrect::empty())
                .into_object();
            SESSION_GATE_OVERRIDE.with(|c| c.set(Some(true)));
            MODIFIERS_HELD_OVERRIDE.with(|c| c.set(Some(false)));
            // #136: Caps Lock / Shift must not leak in from the machine.
            LOGICAL_SHIFT_OVERRIDE.with(|c| c.set(Some(false)));
            let (ctx, _state) = test_context();
            let sink: ITfKeyEventSink = svc.to_interface();
            let lparam = LPARAM(1);
            unsafe {
                assert_eq!(
                    sink.OnTestKeyDown(&ctx, WPARAM(0x41), lparam).unwrap(),
                    BOOL(1)
                );
                assert_eq!(
                    sink.OnTestKeyDown(&ctx, WPARAM(0x41), lparam).unwrap(),
                    BOOL(1)
                );
            }
            assert_eq!(
                svc.engine.borrow().buffer(),
                "a",
                "Word 2010's duplicate callback must not process the key twice"
            );
            SESSION_GATE_OVERRIDE.with(|c| c.set(None));
            MODIFIERS_HELD_OVERRIDE.with(|c| c.set(None));
            LOGICAL_SHIFT_OVERRIDE.with(|c| c.set(None));
        }

        // #36 WO-D3: a VK_PACKET keystroke (OSK/TabTip/SendInput unicode)
        // carrying a printable char is claimed by eat_key (is_key_needed's
        // VK_PACKET arm) but `swallow_key(0xE7)` is true (vk_to_char yields
        // '\0'), so the old `else if !swallow_key(vk)` guard skipped the
        // packet arm: the key was eaten and nothing ever composed.
        #[test]
        fn vk_packet_reaches_composition_instead_of_being_swallowed() {
            let svc = TextService::with_autocorrect(avro_keyboard_parser::Autocorrect::empty())
                .into_object();
            SESSION_GATE_OVERRIDE.with(|c| c.set(Some(true)));
            MODIFIERS_HELD_OVERRIDE.with(|c| c.set(Some(false)));
            let (ctx, _state) = test_context();
            let sink: ITfKeyEventSink = svc.to_interface();
            // 'a' rides in LPARAM bits 16-31 (the scan field), exactly as
            // OSK/SendInput(KEYEVENTF_UNICODE) set it.
            let lparam = LPARAM(('a' as isize) << 16);
            assert!(swallow_key(avro_keyboard_parser::engine::vk::VK_PACKET));
            unsafe {
                assert_eq!(
                    sink.OnTestKeyDown(&ctx, WPARAM(0xE7), lparam).unwrap(),
                    BOOL(1),
                    "a printable VK_PACKET is claimed"
                );
            }
            assert_eq!(
                svc.engine.borrow().buffer(),
                "a",
                "the packet char must reach the composition, not be silently eaten"
            );
            SESSION_GATE_OVERRIDE.with(|c| c.set(None));
            MODIFIERS_HELD_OVERRIDE.with(|c| c.set(None));
        }

        // #36 LENS 4 finding 3: TSF changes the top context via push/pop
        // without a document focus change. The document sinks (text-edit +
        // layout) must follow the new top exactly as they do on OnSetFocus,
        // or they stay advised on the old context and caret-away commits /
        // layout re-anchoring stop firing in apps that push contexts.
        #[test]
        fn context_push_and_pop_move_the_document_sinks() {
            let svc = TextService::with_autocorrect(avro_keyboard_parser::Autocorrect::empty())
                .into_object();
            let (base_ctx, _base_state) = test_context();
            let dim: ITfDocumentMgr = TestDocMgr {
                top: base_ctx.clone(),
            }
            .into_object()
            .to_interface();
            let sink: ITfThreadMgrEventSink = svc.to_interface();
            unsafe {
                sink.OnSetFocus(&dim, None).unwrap();
                // Baseline: focus advised the sinks on the base context.
                assert!(svc
                    .text_layout_sink_ctx
                    .borrow()
                    .as_ref()
                    .is_some_and(|c| TextService_Impl::same_com_object(c, &base_ctx)));

                let (pushed_ctx, pushed_state) = test_context();
                sink.OnPushContext(&pushed_ctx).unwrap();
                for (what, ctx) in [
                    ("text-edit", svc.text_edit_sink_ctx.borrow().clone()),
                    ("layout", svc.text_layout_sink_ctx.borrow().clone()),
                ] {
                    assert!(
                        ctx.as_ref()
                            .is_some_and(|c| TextService_Impl::same_com_object(c, &pushed_ctx)),
                        "{what} sink must be advised on the pushed context"
                    );
                }
                let advised = pushed_state.advised_log.borrow();
                assert!(advised.contains(&ITfTextEditSink::IID));
                assert!(advised.contains(&ITfTextLayoutSink::IID));
                drop(advised);

                // A completed pop: the document manager's top is the base
                // context again (OnPopContext fires before the stack update on
                // some managers, after on others - this is the after shape).
                let dim2: ITfDocumentMgr = TestDocMgr {
                    top: base_ctx.clone(),
                }
                .into_object()
                .to_interface();
                *svc.last_dim.borrow_mut() = Some(dim2);
                sink.OnPopContext(&pushed_ctx).unwrap();
                for (what, ctx) in [
                    ("text-edit", svc.text_edit_sink_ctx.borrow().clone()),
                    ("layout", svc.text_layout_sink_ctx.borrow().clone()),
                ] {
                    assert!(
                        ctx.as_ref()
                            .is_some_and(|c| TextService_Impl::same_com_object(c, &base_ctx)),
                        "{what} sink must follow the pop back to the new top"
                    );
                }
            }
        }

        // ---- #24: the mode pill's editable-text-context gate ----------------

        #[test]
        fn editable_context_probe_grants_only_a_writable_text_range() {
            let (ctx, state) = test_context();
            assert!(crate::edit_session::context_is_editable(123, &ctx));
            // The probe asks for a synchronous READ/WRITE lock (it never
            // writes) under the registered client id: TF_ES_READ would be
            // granted on a read-only document too, losing the TS_E_READONLY
            // signal the gate relies on (see context_is_editable).
            assert_eq!(
                state.requests.borrow()[0],
                (123, TF_ES_READWRITE | TF_ES_SYNC)
            );
        }

        #[test]
        fn editable_context_probe_rejects_a_read_only_document() {
            // Maintainer decision: a read-only text context hides the pill
            // (fail closed). TSF answers TS_E_READONLY in phrSession for a
            // READWRITE request on a read-only document and never runs the
            // session, so the gate must close from the phrSession code.
            let (ctx, state) = test_context();
            state.readonly_session.set(true);
            assert!(!crate::edit_session::context_is_editable(123, &ctx));
        }

        #[test]
        fn editable_context_probe_rejects_a_context_without_a_focused_range() {
            // TSF activates on any hwnd focus; a non-text surface has no
            // focused range to read.
            let (ctx, state) = test_context();
            state.no_selection.set(true);
            assert!(!crate::edit_session::context_is_editable(123, &ctx));
        }

        #[test]
        fn editable_context_probe_rejects_a_refused_session() {
            // The host refused the synchronous lock: fail closed for
            // visibility (no async retry, same as the input-scope read).
            let (ctx, state) = test_context();
            state.refuse_session.set(true);
            assert!(!crate::edit_session::context_is_editable(123, &ctx));
        }

        #[test]
        fn context_push_pop_reprobes_the_pill_gate() {
            let svc = TextService::with_autocorrect(avro_keyboard_parser::Autocorrect::empty())
                .into_object();
            let (editable_ctx, editable_state) = test_context();
            let (plain_ctx, plain_state) = test_context();
            // The pushed non-text context: no focused range.
            plain_state.no_selection.set(true);
            let dim: ITfDocumentMgr = TestDocMgr {
                top: editable_ctx.clone(),
            }
            .into_object()
            .to_interface();
            let sink: ITfThreadMgrEventSink = svc.to_interface();
            unsafe {
                sink.OnSetFocus(&dim, None).unwrap();
                assert!(svc.pill_editable_context.get());
                let probed = editable_state.requests.borrow().len();
                // Pushing the SAME context: already probed, no new session.
                sink.OnPushContext(&editable_ctx).unwrap();
                assert_eq!(editable_state.requests.borrow().len(), probed);
                // Pushing a different (non-text) context: re-probe, gate closes.
                sink.OnPushContext(&plain_ctx).unwrap();
                assert!(!svc.pill_editable_context.get());
                assert_eq!(plain_state.requests.borrow().len(), 1);
                // Popping it: the fake document's top is the editable context
                // again, so the gate re-opens (a stale "hidden" would not).
                sink.OnPopContext(&plain_ctx).unwrap();
                assert!(svc.pill_editable_context.get());
            }
        }

        #[test]
        fn focus_transition_reprobes_the_pill_gate_even_for_the_same_context() {
            // A document can flip read-only while it stays focused: the
            // focus path must not trust the same-context skip.
            let svc = TextService::with_autocorrect(avro_keyboard_parser::Autocorrect::empty())
                .into_object();
            let (ctx, state) = test_context();
            let dim: ITfDocumentMgr = TestDocMgr { top: ctx }.into_object().to_interface();
            let sink: ITfThreadMgrEventSink = svc.to_interface();
            unsafe {
                sink.OnSetFocus(&dim, None).unwrap();
                sink.OnSetFocus(&dim, None).unwrap();
            }
            assert_eq!(state.requests.borrow().len(), 2);
        }

        #[test]
        fn pending_pop_is_deferred_not_probed_against_the_popped_context() {
            // OnPopContext fires BEFORE the stack update (Wine/ReactOS
            // document manager), so GetTop() still returns the popped
            // context. Probing it inline would cache the wrong answer.
            let svc = TextService::with_autocorrect(avro_keyboard_parser::Autocorrect::empty())
                .into_object();
            let (ctx, state) = test_context();
            let dim: ITfDocumentMgr = TestDocMgr { top: ctx.clone() }.into_object().to_interface();
            let sink: ITfThreadMgrEventSink = svc.to_interface();
            unsafe {
                sink.OnSetFocus(&dim, None).unwrap();
                let before = state.requests.borrow().len();
                sink.OnPopContext(&ctx).unwrap();
                assert_eq!(state.requests.borrow().len(), before, "no inline probe");
            }
            // No pill window in a test: the cached answer is dropped, the
            // gate is closed, and the next event re-probes.
            assert!(svc.pill_probed_ctx.borrow().is_none());
            assert!(!svc.pill_editable_context.get());
        }

        #[test]
        fn document_focus_updates_the_pill_text_input_gate() {
            let svc = TextService::with_autocorrect(avro_keyboard_parser::Autocorrect::empty())
                .into_object();
            let (ctx, _state) = test_context();
            let dim: ITfDocumentMgr = TestDocMgr { top: ctx }.into_object().to_interface();
            let sink: ITfThreadMgrEventSink = svc.to_interface();
            unsafe {
                // A focused editable document opens the gate.
                sink.OnSetFocus(&dim, None).unwrap();
                assert!(svc.pill_editable_context.get());
                // Focus leaves every document (image viewer, desktop):
                // the gate closes.
                sink.OnSetFocus(None, &dim).unwrap();
                assert!(!svc.pill_editable_context.get());
            }
        }

        #[test]
        fn advice_cookie_exists_while_composing_and_callback_recomputes_placement() {
            let svc = TextService::with_autocorrect(avro_keyboard_parser::Autocorrect::empty())
                .into_object();
            svc.client_id.set(123);
            svc.engine.borrow_mut().translate('a'); // in-flight word
            assert!(svc.is_composing());

            let (ctx, state) = test_context();
            let dim: ITfDocumentMgr = TestDocMgr { top: ctx.clone() }.into_object().to_interface();
            svc.advise_text_layout_sink(Some(&dim));

            // The advise cookie is recorded on the focused context, and the
            // registered sink is exactly ITfTextLayoutSink.
            assert_ne!(svc.text_layout_sink_cookie.get(), u32::MAX);
            assert!(svc.text_layout_sink_ctx.borrow().is_some());
            let (iid, sink, cookie) = state.advised.borrow().as_ref().unwrap().clone();
            assert_eq!(iid, ITfTextLayoutSink::IID);
            assert_eq!(cookie, svc.text_layout_sink_cookie.get());
            let sink: ITfTextLayoutSink = sink.cast().expect("advised sink is a layout sink");

            // Fire the host's reflow callback with TF_LC_CHANGE while composing.
            let view: ITfContextView = TestView.into_object().to_interface();
            *svc.caret_anchor.borrow_mut() = None;
            unsafe { sink.OnLayoutChange(&ctx, TF_LC_CHANGE, &view).unwrap() };

            // Placement was recomputed through the read session: it asked the
            // fake context for a document lock with the real client id and
            // TF_ES_READ | TF_ES_SYNC, then captured the fresh caret box.
            let requests = state.requests.borrow();
            assert_eq!(requests.len(), 1);
            assert_eq!(requests[0].0, 123);
            assert_eq!(requests[0].1, TF_ES_READ | TF_ES_SYNC);
            drop(requests);
            assert_eq!(*svc.caret_anchor.borrow(), Some((100, 200, 220)));

            // Idempotent unadvise clears the cookie and the remembered context.
            svc.unadvise_text_layout_sink();
            assert_eq!(svc.text_layout_sink_cookie.get(), u32::MAX);
            assert!(svc.text_layout_sink_ctx.borrow().is_none());
            assert!(state.advised.borrow().is_none());
        }

        // #197 symmetry: the text-edit sink now has the layout sink's exact
        // unadvise shape. The advise records the ITfTextEditSink on the fake
        // context; the FIRST unadvise releases it and resets the cookie, and
        // a SECOND unadvise is a safe no-op (focus loss may already have
        // unadvised before Deactivate runs).
        #[test]
        fn text_edit_sink_unadvise_is_idempotent() {
            let svc = TextService::with_autocorrect(avro_keyboard_parser::Autocorrect::empty())
                .into_object();
            let (ctx, state) = test_context();
            let dim: ITfDocumentMgr = TestDocMgr { top: ctx }.into_object().to_interface();
            svc.init_text_edit_sink(Some(&dim));
            assert_ne!(svc.text_edit_sink_cookie.get(), u32::MAX);
            assert!(svc.text_edit_sink_ctx.borrow().is_some());
            {
                let advised = state.advised.borrow();
                let (iid, _sink, cookie) = advised.as_ref().unwrap();
                assert_eq!(
                    *iid,
                    ITfTextEditSink::IID,
                    "the advised sink is the text-edit sink"
                );
                assert_eq!(*cookie, svc.text_edit_sink_cookie.get());
            }
            // First unadvise releases the sink and resets the cookie...
            svc.unadvise_text_edit_sink();
            assert_eq!(svc.text_edit_sink_cookie.get(), u32::MAX);
            assert!(svc.text_edit_sink_ctx.borrow().is_none());
            assert!(state.advised.borrow().is_none());
            // ...and the second is a safe no-op.
            svc.unadvise_text_edit_sink();
            assert_eq!(svc.text_edit_sink_cookie.get(), u32::MAX);
            assert!(svc.text_edit_sink_ctx.borrow().is_none());
            assert!(state.advised.borrow().is_none());
        }

        // #197: Deactivate must unadvise the text-edit sink exactly like the
        // layout sink (it previously released only the layout half). The COM
        // Deactivate call runs against the fake context; everything else it
        // tears down is absent on a never-activated service.
        #[test]
        fn deactivate_unadvises_the_text_edit_sink_like_the_layout_sink() {
            let svc = TextService::with_autocorrect(avro_keyboard_parser::Autocorrect::empty())
                .into_object();
            let (ctx, state) = test_context();
            let dim: ITfDocumentMgr = TestDocMgr { top: ctx }.into_object().to_interface();
            svc.init_text_edit_sink(Some(&dim));
            assert!(state.advised.borrow().is_some());
            let tip: ITfTextInputProcessorEx = svc.to_interface();
            let tip: ITfTextInputProcessor = tip.cast().expect("QI for ITfTextInputProcessor");
            unsafe { tip.Deactivate().unwrap() };
            assert!(
                state.advised.borrow().is_none(),
                "Deactivate must unadvise the text-edit sink, not only the layout sink"
            );
            assert_eq!(svc.text_edit_sink_cookie.get(), u32::MAX);
            assert!(svc.text_edit_sink_ctx.borrow().is_none());
        }

        // #36 LENS 4 finding 2: a TF_ES_ASYNC session can be granted AFTER
        // Deactivate released the service-side references. The session pins
        // the service (keep_alive), so without an activation epoch the engine
        // it advances belongs to the NEXT activation: is_composing() starts
        // true with a stale buffer and the preedit targets an old context.
        #[test]
        fn queued_session_is_dropped_after_deactivate() {
            let svc = TextService::with_autocorrect(avro_keyboard_parser::Autocorrect::empty())
                .into_object();
            let (ctx, state) = test_context();
            state.queue_sessions.set(true);
            let _ = svc.request(&ctx, SessionAction::Char('a'));
            let queued = state
                .queued
                .borrow()
                .clone()
                .expect("the fake host queued the session");
            // Deactivate ends the activation the session was created for.
            let tip: ITfTextInputProcessorEx = svc.to_interface();
            let tip: ITfTextInputProcessor = tip.cast().expect("QI for ITfTextInputProcessor");
            unsafe { tip.Deactivate().unwrap() };
            // ...then the queued session is finally granted.
            let _ = unsafe { queued.DoEditSession(7) };
            assert_eq!(
                svc.engine.borrow().buffer(),
                "",
                "a session queued before Deactivate must not advance the engine"
            );
            assert!(
                !svc.is_composing(),
                "the next activation must not start composing from a stale session"
            );
        }

        // The positive control: the same queued session run while its
        // activation is still current advances the engine normally.
        #[test]
        fn queued_session_in_the_current_activation_still_runs() {
            let svc = TextService::with_autocorrect(avro_keyboard_parser::Autocorrect::empty())
                .into_object();
            let (ctx, state) = test_context();
            state.queue_sessions.set(true);
            let _ = svc.request(&ctx, SessionAction::Char('a'));
            let queued = state
                .queued
                .borrow()
                .clone()
                .expect("the fake host queued the session");
            let _ = unsafe { queued.DoEditSession(7) };
            assert_eq!(svc.engine.borrow().buffer(), "a");
        }

        // #197 TOCTOU close, full session path: the fake host grants a
        // synchronous cookie, so this drives the REAL EditSession. Reconvert
        // verified "আমি" in its own read; the host then flipped the
        // selection. The in-cookie re-verify must see the flipped text,
        // mismatch the retained CommitSource output, and abort the session
        // — no seeding (engine buffer stays empty), no composition.
        #[test]
        fn reconvert_session_aborts_when_range_text_flips_under_the_cookie() {
            let svc = TextService::with_autocorrect(avro_keyboard_parser::Autocorrect::empty())
                .into_object();
            svc.record_commit_source(CommitSource {
                source: "ami".to_string(),
                options: EngineOptions::default(),
                output: "আমি".to_string(),
                candidates: vec!["আমি".to_string()],
            });
            let (ctx, _state) = test_context();
            // The selection NOW covers different text than at Reconvert time.
            let flipped = text_range("পুরনো লেখা");
            let _ = svc.request(
                &ctx,
                SessionAction::Reconvert {
                    source: "ami".to_string(),
                    options: EngineOptions::default(),
                    expected: "আমি".to_string(),
                    range: Some(flipped),
                },
            );
            assert_eq!(
                svc.engine.borrow().buffer(),
                "",
                "an aborted reconversion must not seed the engine"
            );
            assert!(
                svc.composition.borrow().is_none(),
                "an aborted reconversion must not open a composition"
            );
        }

        // The complementary row: when the range text still equals the
        // retained output UNDER the cookie, the re-verify passes and the
        // session seeds the engine (the fake context has no
        // ITfContextComposition, so StartComposition cannot run — the
        // seeding is the observable half of the pass branch).
        #[test]
        fn reconvert_session_seeds_when_range_text_matches_under_the_cookie() {
            let svc = TextService::with_autocorrect(avro_keyboard_parser::Autocorrect::empty())
                .into_object();
            svc.record_commit_source(CommitSource {
                source: "ami".to_string(),
                options: EngineOptions::default(),
                output: "আমি".to_string(),
                candidates: vec!["আমি".to_string()],
            });
            let (ctx, _state) = test_context();
            let range = text_range("আমি");
            let _ = svc.request(
                &ctx,
                SessionAction::Reconvert {
                    source: "ami".to_string(),
                    options: EngineOptions::default(),
                    expected: "আমি".to_string(),
                    range: Some(range),
                },
            );
            assert_eq!(
                svc.engine.borrow().buffer(),
                "ami",
                "a verified range must seed the engine under the cookie"
            );
            assert!(svc.composition.borrow().is_none());
        }

        // #179 ruling (2026-11-20): a Ctrl/Alt/Win-modified app shortcut arrives
        // NON-EATEN — eat_key's modifier gate declines it up front ("finish the
        // word, then copy"). The commit itself needs a live TSF context (the
        // non-eaten branch of process_key); what a unit test pins is the gate
        // half — the key passes through uneaten and the in-flight word is
        // untouched by the gate. The commit decision is pinned by the decision
        // table in non_eaten_modified_key_commits_bare_modifier_does_not.
        #[test]
        fn ctrl_combo_passes_through_not_eaten() {
            let svc = TextService::with_autocorrect(avro_keyboard_parser::Autocorrect::empty())
                .into_object();
            svc.engine.borrow_mut().translate('a');
            assert!(svc.is_composing());
            MODIFIERS_HELD_OVERRIDE.with(|c| c.set(Some(true)));
            assert_eq!(
                svc.eat_key(0x43, 'C'),
                BOOL(0),
                "a Ctrl-modified key is an app shortcut — never eaten"
            );
            assert!(
                svc.is_composing(),
                "the modifier gate passes the key through without ending the word"
            );
            MODIFIERS_HELD_OVERRIDE.with(|c| c.set(None));
        }

        // #179 ruling (2026-11-20): the non-eaten branch's decision table. A
        // modified key (arriving non-eaten — see ctrl_combo_passes_through_not_
        // eaten) commits the in-flight word BEFORE the app sees the key; a BARE
        // modifier keydown never does. The rows pin `non_eaten_key_action` (the
        // pure seam); the modified-key row holds because the fn only sees the
        // key's own VK — eat_key's modifier gate already declined the combo
        // upstream, so the held Ctrl/Alt/Win state never reaches this table.
        #[test]
        fn non_eaten_modified_key_commits_bare_modifier_does_not() {
            // Service half: an in-flight word plus a Ctrl-modified key passes
            // the gate untouched (the commit is the non-eaten branch's job).
            let svc = TextService::with_autocorrect(avro_keyboard_parser::Autocorrect::empty())
                .into_object();
            svc.engine.borrow_mut().translate('m');
            assert!(svc.is_composing());
            MODIFIERS_HELD_OVERRIDE.with(|c| c.set(Some(true)));
            assert_eq!(svc.eat_key(0x43, 'C'), BOOL(0));
            assert!(svc.is_composing());
            MODIFIERS_HELD_OVERRIDE.with(|c| c.set(None));
            // Decision table: (composing, predicting, vk, uiless_active,
            // integrated_style) -> action. VK space = 0x20, VK_CONTROL = 0x11.
            // Modified key while composing (Ctrl+C, vk 0x43): commit first, then
            // the app sees the key ("finish the word, then copy").
            assert_eq!(
                non_eaten_key_action(true, false, 0x43, false, false),
                NonEatenAction::CommitBeforePassThrough
            );
            // Plain released key while composing (space, 0x20): the same commit.
            assert_eq!(
                non_eaten_key_action(true, false, 0x20, false, false),
                NonEatenAction::CommitBeforePassThrough
            );
            // BARE modifier keydown while composing (VK_CONTROL, 0x11): never
            // commits — the word survives the modifier press.
            assert_eq!(
                non_eaten_key_action(true, false, 0x11, false, false),
                NonEatenAction::BareModifierPassThrough
            );
            // UILess integrated element owns nav keys while composing
            // (Up/Down/Esc/Enter): no commit, no dismiss.
            assert_eq!(
                non_eaten_key_action(true, false, VK_UP, true, true),
                NonEatenAction::ElementOwns
            );
            // Predicting + released key: dismiss the strip only.
            assert_eq!(
                non_eaten_key_action(false, true, 0x20, false, false),
                NonEatenAction::DismissPredictions
            );
            // Idle (not composing, not predicting): nothing to do.
            assert_eq!(
                non_eaten_key_action(false, false, 0x20, false, false),
                NonEatenAction::PassThrough
            );
        }

        // ---- WO5.8: the commit -> Predicting-state wire (issue #35) --------
        // Extends the fake-context harness above: keys feed the engine through
        // the same `translate` path a `SessionAction::Char` session runs, and
        // the commit runs the REAL `SessionAction::Commit` edit session
        // (`EditSession::commit_composition` -> `engine.commit` ->
        // `enter_predicting`), so the assertions exercise the production
        // choke point rather than a reimplementation.

        /// Hermetic scripted LM: the parser trait with a fixed successor map,
        /// so the TSF test never depends on the LM pack blobs (the real
        /// `FstLm` path is covered by parser/tests/predict_next.rs).
        struct ScriptedLm(&'static [(&'static str, &'static [&'static str])]);

        impl avro_keyboard_parser::lm::LanguageModel for ScriptedLm {
            fn unigram(&self, _w: &str) -> u32 {
                1
            }
            fn bigram(&self, _prev: &str, _w: &str) -> u32 {
                1
            }
            fn successors(&self, ctx: &[&str], k: usize) -> Vec<String> {
                let Some(last) = ctx.last().copied() else {
                    return Vec::new();
                };
                let mut out: Vec<String> = self
                    .0
                    .iter()
                    .find(|(prev, _)| *prev == last)
                    .map(|(_, succ)| succ.iter().map(|s| (*s).to_string()).collect())
                    .unwrap_or_default();
                out.truncate(k);
                out
            }
        }

        /// LM attached but with no successor for anything: pins the gate's
        /// "predictions empty" arm separately from "LM absent".
        struct NoSuccessor;

        impl avro_keyboard_parser::lm::LanguageModel for NoSuccessor {
            fn unigram(&self, _w: &str) -> u32 {
                0
            }
            fn bigram(&self, _prev: &str, _w: &str) -> u32 {
                0
            }
            fn successors(&self, _ctx: &[&str], _k: usize) -> Vec<String> {
                Vec::new()
            }
        }

        /// A service whose engine is REPLACED by a bare one: no bundled word
        /// DB and no LM pack. Necessary because `TextService::with_autocorrect`
        /// auto-attaches `%APPDATA%\AvroKeyboard\lm` (present in this
        /// environment), which would make the "LM absent" arm non-hermetic.
        /// The commit path is identical; only the bundled inputs differ.
        fn bare_service(
            predict: bool,
            lm: Option<std::sync::Arc<dyn avro_keyboard_parser::lm::LanguageModel>>,
        ) -> windows::core::ComObject<TextService> {
            let svc = TextService::with_autocorrect(avro_keyboard_parser::Autocorrect::empty())
                .into_object();
            let mut engine = Engine::new(EngineOptions {
                predict,
                ..Default::default()
            });
            if let Some(lm) = lm {
                engine.attach_lm(lm);
            }
            *svc.engine.borrow_mut() = engine;
            svc
        }

        /// Key feed: the engine's per-character path (what
        /// `SessionAction::Char` runs) — "ami" composes to "আমি".
        fn type_word(svc: &windows::core::ComObject<TextService>, word: &str) {
            for ch in word.chars() {
                svc.engine.borrow_mut().translate(ch);
            }
        }

        /// Commit through the real key handler: Space while composing is the
        /// non-eaten word separator (the engine does not claim VK_SPACE), so
        /// the key handler runs the REAL `SessionAction::Commit` edit session —
        /// the same path Space/Enter/focus-loss take. The key gate may or may
        /// not claim the key depending on the test thread's layout, but Space
        /// is never claimed, so both outcomes take the commit branch.
        fn commit_word(svc: &windows::core::ComObject<TextService>, ctx: &ITfContext) {
            let sink: ITfKeyEventSink = svc.to_interface();
            unsafe {
                let _ = sink
                    .OnTestKeyDown(
                        ctx,
                        WPARAM(avro_keyboard_parser::engine::vk::VK_SPACE as usize),
                        LPARAM(0),
                    )
                    .unwrap();
            }
        }

        fn send_test_key(
            svc: &windows::core::ComObject<TextService>,
            ctx: &ITfContext,
            vk: usize,
        ) -> BOOL {
            let sink: ITfKeyEventSink = svc.to_interface();
            unsafe { sink.OnTestKeyDown(ctx, WPARAM(vk), LPARAM(0)).unwrap() }
        }

        #[test]
        fn predict_on_commit_enters_predicting_with_lm_successors() {
            let svc = bare_service(
                true,
                Some(std::sync::Arc::new(ScriptedLm(&[
                    ("আমি", &["ভালো"]),
                    ("ভালো", &["আছি"]),
                ]))),
            );
            let (ctx, _state) = test_context();
            type_word(&svc, "ami");
            assert!(svc.is_composing());
            assert!(
                !svc.engine.borrow().predicting(),
                "mid-word is never the Predicting state"
            );
            commit_word(&svc, &ctx);
            let e = svc.engine.borrow();
            assert!(
                e.predicting(),
                "after a commit the engine must be in the Predicting state (issue #35)"
            );
            assert_eq!(
                e.last_candidates(),
                &["ভালো".to_string()],
                "candidates must be the LM's successors of the committed word, \
                         not the classic list"
            );
            assert_eq!(e.selected_index(), Some(0));
        }

        #[test]
        fn predict_off_commit_leaves_classic_state_untouched() {
            // LM attached, Predict OFF: the gate is the option, not the LM.
            let svc = bare_service(
                false,
                Some(std::sync::Arc::new(ScriptedLm(&[
                    ("আমি", &["ভালো"]),
                    ("ভালো", &["আছি"]),
                ]))),
            );
            let (ctx, _state) = test_context();
            type_word(&svc, "ami");
            assert_eq!(svc.engine.borrow().selected_index(), Some(0));
            commit_word(&svc, &ctx);
            let e = svc.engine.borrow();
            assert!(
                !e.predicting(),
                "Predict=off must never enter the Predicting state"
            );
            assert!(
                e.last_candidates().is_empty(),
                "the commit path must not synthesize predictions when off"
            );
            assert_eq!(
                e.selected_index(),
                Some(0),
                "the commit path leaves the classic selection index untouched"
            );
            drop(e);
            // The next word's classic candidate list/order is byte-identical
            // to the pre-change classic pipeline (the list the old build
            // showed mid-word).
            type_word(&svc, "ami");
            let e = svc.engine.borrow();
            assert_eq!(e.last_candidates(), &["আমি".to_string()]);
            assert_eq!(e.selected_index(), Some(0));
        }

        #[test]
        fn predict_on_without_lm_stays_inert_after_commit() {
            let svc = bare_service(true, None);
            let (ctx, _state) = test_context();
            type_word(&svc, "ami");
            commit_word(&svc, &ctx);
            let e = svc.engine.borrow();
            assert!(!e.predicting(), "no LM -> inert even with Predict ON");
            assert!(e.last_candidates().is_empty());
            assert_eq!(e.selected_index(), Some(0));
        }

        #[test]
        fn predict_on_with_lm_but_no_successor_stays_inert_after_commit() {
            // History is non-empty (the word committed) but the LM has no
            // successor for it: the gate's third condition keeps it inert.
            let svc = bare_service(true, Some(std::sync::Arc::new(NoSuccessor)));
            let (ctx, _state) = test_context();
            type_word(&svc, "ami");
            commit_word(&svc, &ctx);
            let e = svc.engine.borrow();
            assert!(!e.predicting());
            assert!(e.last_candidates().is_empty());
            assert_eq!(e.selected_index(), Some(0));
        }

        #[test]
        fn predict_on_empty_history_stays_inert_before_any_commit() {
            // The commit path cannot have an empty history after a real commit
            // (a commit always records a non-empty word), so the empty-history
            // arm is pinned at the same engine gate the commit path calls.
            let svc = bare_service(
                true,
                Some(std::sync::Arc::new(ScriptedLm(&[("আমি", &["ভালো"])]))),
            );
            assert!(
                !svc.engine.borrow_mut().enter_predicting(),
                "empty history -> inert even with Predict ON + LM"
            );
            assert!(svc.engine.borrow().last_candidates().is_empty());
        }

        #[test]
        fn predicting_enter_picks_table() {
            assert!(predicting_enter_picks(true, true));
            assert!(!predicting_enter_picks(true, false));
            assert!(!predicting_enter_picks(false, true));
            assert!(!predicting_enter_picks(false, false));
        }

        #[test]
        fn passive_predicting_enter_releases_and_dismisses() {
            SESSION_GATE_OVERRIDE.with(|c| c.set(Some(true)));
            MODIFIERS_HELD_OVERRIDE.with(|c| c.set(Some(false)));
            let svc = bare_service(
                true,
                Some(std::sync::Arc::new(ScriptedLm(&[
                    ("আমি", &["ভালো"]),
                    ("ভালো", &["আছি"]),
                ]))),
            );
            let (ctx, _state) = test_context();
            type_word(&svc, "ami");
            commit_word(&svc, &ctx);
            {
                let e = svc.engine.borrow();
                assert!(e.predicting(), "Space commit enters Predicting");
                assert!(!e.manually_selected(), "strip is still passive");
            }
            let eaten = send_test_key(&svc, &ctx, VK_RETURN as usize);
            assert_eq!(eaten, BOOL(0), "passive Enter must not be eaten (#132)");
            let e = svc.engine.borrow();
            assert!(!e.predicting(), "passive Enter dismisses the strip");
            assert!(e.last_candidates().is_empty());
            assert_eq!(e.selected_index(), None);
            drop(e);
            SESSION_GATE_OVERRIDE.with(|c| c.set(None));
            MODIFIERS_HELD_OVERRIDE.with(|c| c.set(None));
        }

        #[test]
        fn navigated_predicting_enter_picks() {
            SESSION_GATE_OVERRIDE.with(|c| c.set(Some(true)));
            MODIFIERS_HELD_OVERRIDE.with(|c| c.set(Some(false)));
            let svc = bare_service(
                true,
                Some(std::sync::Arc::new(ScriptedLm(&[
                    ("আমি", &["ভালো"]),
                    ("ভালো", &["আছি"]),
                ]))),
            );
            let (ctx, _state) = test_context();
            type_word(&svc, "ami");
            commit_word(&svc, &ctx);
            assert!(svc.engine.borrow().predicting());
            // Navigate via the real key path: VK_DOWN -> SelectNext session.
            // (Single successor wraps to row 0, but select_candidate still
            // marks manually_selected — the intent signal #132 keys on.)
            let down = send_test_key(&svc, &ctx, VK_DOWN as usize);
            assert_eq!(down, BOOL(1), "Down navigates the prediction strip");
            assert!(
                svc.engine.borrow().manually_selected(),
                "navigation marks the strip manually selected"
            );
            let eaten = send_test_key(&svc, &ctx, VK_RETURN as usize);
            assert_eq!(eaten, BOOL(1), "navigated Enter picks the prediction");
            // PredictSelect ran synchronously: ভালো picked, strip chained
            // to ভালো's successors — evidence no session queue is needed.
            let e = svc.engine.borrow();
            assert!(e.predicting(), "pick chains into fresh Predicting");
            assert_eq!(e.last_candidates(), &["আছি".to_string()]);
            assert!(!e.manually_selected(), "fresh strip is passive again");
            drop(e);
            SESSION_GATE_OVERRIDE.with(|c| c.set(None));
            MODIFIERS_HELD_OVERRIDE.with(|c| c.set(None));
        }

        // ---- #131: separator commit ordering ---------------------------
        // In hosts that defer the edit session, a pass-through Space is
        // inserted by the app at the pre-commit caret (composition start)
        // BEFORE the queued commit snaps it — the space strands before the
        // word. The fix eats the key and seals word+separator inside the
        // commit session; Enter/punctuation keep pass-through only when a
        // sync commit demonstrably ran.

        #[test]
        fn separator_for_table() {
            assert_eq!(separator_for(VK_SPACE, '\0', false), Some(" ".to_string()));
            assert_eq!(
                separator_for(VK_RETURN, '\0', false),
                Some("\r\n".to_string())
            );
            assert_eq!(separator_for(0xBE, '\0', false), Some(".".to_string()));
            assert_eq!(separator_for(0xBC, '\0', false), Some(",".to_string()));
            assert_eq!(separator_for(0x70, '\0', false), None, "F1 -> no separator");
            assert_eq!(separator_for(VK_UP, '\0', false), None);
            // Letters: vk_to_char's case follows the thread's shift/caps
            // state, so pin the mapping modulo case (while composing a
            // letter is eaten-branch anyway and never reaches here).
            assert_eq!(
                separator_for(0x41, '\0', false).map(|s| s.to_ascii_lowercase()),
                Some("a".to_string())
            );
            assert_eq!(
                separator_for(VK_SPACE, '\0', true),
                None,
                "a held modifier never eats (#179)"
            );
            assert_eq!(separator_for(0xBE, '\0', true), None);
            assert_eq!(
                separator_for(avro_keyboard_parser::engine::vk::VK_PACKET, 'x', false),
                Some("x".to_string())
            );
            assert_eq!(
                separator_for(avro_keyboard_parser::engine::vk::VK_PACKET, '\0', false),
                None
            );
        }

        fn space_key(svc: &windows::core::ComObject<TextService>, ctx: &ITfContext) -> BOOL {
            let sink: ITfKeyEventSink = svc.to_interface();
            unsafe {
                sink.OnTestKeyDown(ctx, WPARAM(VK_SPACE as usize), LPARAM(0))
                    .unwrap()
            }
        }

        #[test]
        fn space_in_queue_mode_is_eaten_and_seals_word_plus_space_on_drain() {
            let svc = bare_service(
                true,
                Some(std::sync::Arc::new(ScriptedLm(&[("আমি", &["ভালো"])]))),
            );
            let (ctx, state) = test_context();
            type_word(&svc, "ami");
            assert!(svc.is_composing());
            let (range, sets) = recording_range();
            install_composition(&svc, range);
            state.queue_sessions.set(true);
            let eaten = space_key(&svc, &ctx);
            assert_eq!(
                eaten,
                BOOL(1),
                "Space while composing is eat-and-insert (#131)"
            );
            assert!(
                svc.is_composing(),
                "the commit session is queued, not yet run"
            );
            let queued = state
                .queued
                .borrow()
                .clone()
                .expect("the fake host queued the commit session");
            let _ = unsafe { queued.DoEditSession(7) };
            assert!(!svc.is_composing());
            assert!(
                svc.engine.borrow().predicting(),
                "the drained commit enters Predicting like any commit"
            );
            assert_eq!(
                sets.borrow().as_slice(),
                ["আমি ".to_string()],
                "the sealed text is the word plus the space"
            );
        }

        #[test]
        fn space_in_sync_mode_is_eaten_and_seals_word_plus_space() {
            let svc = bare_service(
                true,
                Some(std::sync::Arc::new(ScriptedLm(&[("আমি", &["ভালো"])]))),
            );
            let (ctx, _state) = test_context();
            type_word(&svc, "ami");
            let (range, sets) = recording_range();
            install_composition(&svc, range);
            let eaten = space_key(&svc, &ctx);
            assert_eq!(eaten, BOOL(1));
            assert!(!svc.is_composing(), "the sync commit ran inline");
            assert_eq!(sets.borrow().as_slice(), ["আমি ".to_string()]);
        }

        #[test]
        fn return_in_sync_mode_passes_through_after_sync_commit() {
            let svc = bare_service(
                true,
                Some(std::sync::Arc::new(ScriptedLm(&[("আমি", &["ভালো"])]))),
            );
            let (ctx, _state) = test_context();
            type_word(&svc, "ami");
            let (range, _sets) = recording_range();
            install_composition(&svc, range);
            let sink: ITfKeyEventSink = svc.to_interface();
            let eaten = unsafe {
                sink.OnTestKeyDown(&ctx, WPARAM(VK_RETURN as usize), LPARAM(0))
                    .unwrap()
            };
            assert_eq!(eaten, BOOL(0), "sync commit ran — Enter passes through");
            assert!(!svc.is_composing());
            assert!(svc.engine.borrow().predicting());
        }

        #[test]
        fn return_in_queue_mode_is_eaten_and_seals_word_plus_crlf_on_drain() {
            let svc = bare_service(true, None);
            let (ctx, state) = test_context();
            type_word(&svc, "ami");
            let (range, sets) = recording_range();
            install_composition(&svc, range);
            state.queue_sessions.set(true);
            let sink: ITfKeyEventSink = svc.to_interface();
            let eaten = unsafe {
                sink.OnTestKeyDown(&ctx, WPARAM(VK_RETURN as usize), LPARAM(0))
                    .unwrap()
            };
            assert_eq!(
                eaten,
                BOOL(1),
                "sync refused — eat and insert the separator in-session"
            );
            assert!(svc.is_composing(), "nothing ran; the fallback is queued");
            let queued = state
                .queued
                .borrow()
                .clone()
                .expect("the fake host queued the fallback commit");
            let _ = unsafe { queued.DoEditSession(7) };
            assert!(!svc.is_composing());
            assert_eq!(sets.borrow().as_slice(), ["আমি\r\n".to_string()]);
        }

        #[test]
        fn owner_climbs_to_the_in_process_boundary_window() {
            // SAFETY: creates and destroys two of our own STATIC popup
            // windows on this thread; handles are checked and torn down here.
            unsafe {
                use windows::Win32::UI::WindowsAndMessaging::{
                    CreateWindowExW, DestroyWindow, WINDOW_EX_STYLE, WS_POPUP,
                };
                let owner = CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    windows::core::w!("STATIC"),
                    None,
                    WS_POPUP,
                    0,
                    0,
                    10,
                    10,
                    None,
                    None,
                    None,
                    None,
                )
                .expect("owner window");
                let owned = CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    windows::core::w!("STATIC"),
                    None,
                    WS_POPUP,
                    0,
                    0,
                    10,
                    10,
                    Some(owner),
                    None,
                    None,
                    None,
                )
                .expect("owned window");
                assert_eq!(
                    in_process_top(owned),
                    owner,
                    "climbs from the owned window to its in-process owner"
                );
                assert_eq!(
                    in_process_top(owner),
                    owner,
                    "an ownerless top-level is its own boundary"
                );
                let _ = DestroyWindow(owned);
                let _ = DestroyWindow(owner);
            }
        }

        #[test]
        fn child_climbs_to_its_in_process_popup_parent() {
            // SAFETY: creates and destroys two of our own STATIC windows on
            // this thread (a popup parent + a WS_CHILD child); handles are
            // checked and torn down here.
            unsafe {
                use windows::Win32::UI::WindowsAndMessaging::{
                    CreateWindowExW, DestroyWindow, WINDOW_EX_STYLE, WS_CHILD, WS_POPUP,
                };
                let parent = CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    windows::core::w!("STATIC"),
                    None,
                    WS_POPUP,
                    0,
                    0,
                    10,
                    10,
                    None,
                    None,
                    None,
                    None,
                )
                .expect("popup parent");
                let child = CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    windows::core::w!("STATIC"),
                    None,
                    WS_CHILD,
                    0,
                    0,
                    5,
                    5,
                    Some(parent),
                    None,
                    None,
                    None,
                )
                .expect("child window");
                assert_eq!(
                    in_process_top(child),
                    parent,
                    "a child climbs to its in-process popup parent"
                );
                let _ = DestroyWindow(child);
                let _ = DestroyWindow(parent);
            }
        }

        #[test]
        fn foreign_window_has_no_in_process_top() {
            // SAFETY: read-only queries on a system-provided window handle;
            // nothing is created or destroyed.
            unsafe {
                assert_eq!(
                    in_process_top(HWND::default()),
                    HWND::default(),
                    "null input yields no owner"
                );
                use windows::Win32::UI::WindowsAndMessaging::GetShellWindow;
                let foreign = GetShellWindow();
                let mut pid = 0u32;
                GetWindowThreadProcessId(foreign, Some(&mut pid));
                if foreign.0.is_null() || pid == GetCurrentProcessId() {
                    return; // no foreign window to probe on this desktop
                }
                assert_eq!(
                    in_process_top(foreign),
                    HWND::default(),
                    "a foreign start window yields no owner"
                );
            }
        }

        /// Pins the PLATFORM assumption the popup ownership relies on (a
        /// creation owner is readable back as GW_OWNER), not our code: it
        /// would pass with the production change reverted.
        #[test]
        fn creation_owner_is_reported_as_gw_owner() {
            // SAFETY: creates and destroys two of our own STATIC popup
            // windows on this thread; handles are checked and torn down here.
            unsafe {
                use windows::Win32::UI::WindowsAndMessaging::{
                    CreateWindowExW, DestroyWindow, GetWindow, GW_OWNER, WINDOW_EX_STYLE, WS_POPUP,
                };
                let owner = CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    windows::core::w!("STATIC"),
                    None,
                    WS_POPUP,
                    0,
                    0,
                    10,
                    10,
                    None,
                    None,
                    None,
                    None,
                )
                .expect("owner window");
                let owned = CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    windows::core::w!("STATIC"),
                    None,
                    WS_POPUP,
                    0,
                    0,
                    10,
                    10,
                    Some(owner),
                    None,
                    None,
                    None,
                )
                .expect("owned popup");
                assert_eq!(
                    GetWindow(owned, GW_OWNER).expect("GW_OWNER read"),
                    owner,
                    "the platform reports the creation owner through GW_OWNER"
                );
                let _ = DestroyWindow(owned);
                let _ = DestroyWindow(owner);
            }
        }
    }
}

/// Highest ancestor of `wnd` that still belongs to this process; null when
/// `wnd` itself is null or foreign.
///
/// A candidate popup's owner must be in-process because an owned window is
/// destroyed together with its owner: a foreign owner would tie the popup's
/// lifetime to another process's window. (Measured: a cross-process owner is
/// NOT rejected — CreateWindowExW accepts it and a runtime change succeeds,
/// visible or hidden; the lifetime coupling is the real reason.) In UWP hosts
/// the boundary window is the app's own CoreWindow (an owned popup under it is
/// not shell-cloaked, unlike an unowned top-level).
///
/// # Safety
/// `wnd` must be a valid window handle or null; the walk stops at the desktop
/// root, which is not a window of this process.
unsafe fn in_process_top(wnd: HWND) -> HWND {
    if wnd.0.is_null() {
        return HWND::default();
    }
    let pid = GetCurrentProcessId();
    let mut cur = wnd;
    loop {
        let Ok(parent) = GetParent(cur) else {
            break;
        };
        if parent.0.is_null() {
            break;
        }
        let mut parent_pid = 0u32;
        GetWindowThreadProcessId(parent, Some(&mut parent_pid));
        if parent_pid != pid {
            break;
        }
        cur = parent;
    }
    // Validate the RESULT, not the input: cross-process parent/child pairs
    // exist, so a foreign start window can still have an in-process ancestor.
    let mut cur_pid = 0u32;
    GetWindowThreadProcessId(cur, Some(&mut cur_pid));
    if cur_pid == pid {
        cur
    } else {
        HWND::default()
    }
}

/// `EnumThreadWindows` callback: records the first `Windows.UI.Core.CoreWindow`
/// on the thread into the HWND behind `lparam`.
///
/// The first CoreWindow enumerated on our thread is the app's own window (the
/// boundary the popup owner is promoted to). A multi-view UWP process can have
/// several CoreWindows; the first one wins here.
extern "system" fn find_core_window(hwnd: HWND, lparam: LPARAM) -> BOOL {
    // SAFETY: lparam is a valid *mut HWND for the duration of the enumeration
    // (a local in popup_owner), and the class buffer is a local array.
    unsafe {
        let mut buf = [0u16; 64];
        let n = GetClassNameW(hwnd, &mut buf) as usize;
        // Compare the UTF-16 slice directly (no String allocation per
        // enumerated window); the class name is ASCII, so encode_utf16 is
        // exact.
        if buf[..n]
            .iter()
            .copied()
            .eq("Windows.UI.Core.CoreWindow".encode_utf16())
        {
            *(lparam.0 as *mut HWND) = hwnd;
            return BOOL(0);
        }
        BOOL(1)
    }
}
