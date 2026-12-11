//! AvroKeyboard TSF text service — inproc COM DLL.
//!
//! Registered with `regsvr32 AvroKeyboard.dll` via DllRegisterServer. No UI
//! lives here (the DLL is loaded into every app); see crates/config.

// The lib target is named `AvroKeyboard` on purpose: the cdylib ships as
// AvroKeyboard.dll, the filename TIP registration points at.
// This allow is crate-wide, not just for the crate name: on main this crate
// has exactly one non_snake_case lint (the name itself), so nothing else is
// hidden today - keep it that way when adding items.
#![allow(non_snake_case)]

mod active;
mod badge;
mod candidate_window;
mod com;
mod display_attr;
mod edit_session;
mod input_scope;
mod lang_bar;
mod linguistic_alternates;
mod log;
mod reconversion;
mod registration;
mod search_provider;
mod service;
mod settings;
mod theme;
mod ui_element;
mod uia;
mod version;

use windows::core::GUID;

/// Version reported by the TIP's version-query COM interface (and stamped
/// into the DLL's VERSIONINFO string table by build.rs).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Bangla (Bangladesh) locale id — the DEFAULT profile language.
pub const BANGLA_LANGID: u16 = 0x0845;

/// Bengali (India) locale id — legacy profile language, still registered
/// alongside bn-BD so existing enables keep working.
pub const BANGLA_LANGID_LEGACY: u16 = 0x0445;

/// English (United States) locale id — the latin fallback profile's langid,
/// so the TIP is selectable under English.
pub const ENGLISH_LANGID: u16 = 0x0409;

/// CLSID of the AvroKeyboard text service (inproc COM class).
pub const CLSID_AVROKEYBOARD: GUID = GUID::from_u128(0x48e0917f_240b_4786_b6df_9c20736e73e8);

/// GUID of the AvroKeyboard input profile — registered under bn-BD
/// (0x0845, the default) AND bn-IN (0x0445, legacy); see registration.rs.
pub const PROFILE_AVROKEYBOARD: GUID = GUID::from_u128(0x9a808248_44dc_43d6_b384_0005c5626714);

/// GUID of the AvroKeyboard latin fallback profile for langid 0x0409 —
/// lets the TIP be selected as an input under English (US).
pub const PROFILE_AVROKEYBOARD_EN: GUID = GUID::from_u128(0x5f7b3c1d_9e42_4a81_8c0d_6a2b4e5f7c90);
