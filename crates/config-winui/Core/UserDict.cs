namespace AvroKeyboardConfig.Core;

/// 1:1 mirror of crates/config/src/user_dict.rs — %APPDATA%\AvroKeyboard\
/// user.dict, UTF-8, one "key value" per line (split on the FIRST space;
/// values may contain spaces), '/'-prefixed comments skipped, insertion
/// order preserved, last-write-wins. Same layout as the bundled autodict
/// so files are interchangeable.
public sealed class UserDict
{
    public sealed record Entry(string Key, string Value);

    public readonly List<Entry> Entries = new();

    public static string DefaultPath => Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData),
        "AvroKeyboard", "user.dict");

    public int Count => Entries.Count;

    /// Find the index of an entry by exact key (case-sensitive, like the Rust
    /// HashMap keying). -1 when absent.
    public int IndexOf(string key)
    {
        for (int i = 0; i < Entries.Count; i++)
            if (Entries[i].Key == key) return i;
        return -1;
    }

    /// Insert or replace; returns true when this is a NEW entry.
    public bool Upsert(string key, string value)
    {
        int i = IndexOf(key);
        if (i >= 0)
        {
            Entries[i] = new Entry(key, value);
            return false;
        }
        Entries.Add(new Entry(key, value));
        return true;
    }

    public bool Remove(string key)
    {
        int i = IndexOf(key);
        if (i < 0) return false;
        Entries.RemoveAt(i);
        return true;
    }

    /// Merge another file's contents (Import): upsert per line.
    public int ImportText(string text)
    {
        int added = 0;
        foreach (var (key, value) in ParseLines(text))
            if (Upsert(key, value)) added++;
        return added;
    }

    public string ToFileString()
    {
        var sb = new System.Text.StringBuilder();
        foreach (var e in Entries)
            sb.Append(e.Key).Append(' ').Append(e.Value).Append('\n');
        return sb.ToString();
    }

    /// Write the dictionary atomically: a temp file beside the target is
    /// filled first, then moved over user.dict, so a crash or a full disk
    /// never leaves a truncated file. Returns false when the target cannot be
    /// replaced (locked by a TSF host, read-only, denied) instead of throwing
    /// — the caller decides how to surface it. The on-disk format is
    /// unchanged: UTF-8 without BOM, byte-identical to Rust's fs::write.
    public bool Save(string? path = null)
    {
        path ??= DefaultPath;
        string? dir = Path.GetDirectoryName(path);
        string temp = Path.Combine(dir ?? ".", $"{Path.GetFileName(path)}.{Guid.NewGuid():N}.tmp");
        try
        {
            if (!string.IsNullOrEmpty(dir))
                Directory.CreateDirectory(dir);
            File.WriteAllText(temp, ToFileString(), new System.Text.UTF8Encoding(false));
            File.Move(temp, path, overwrite: true);
            return true;
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException
            or System.Security.SecurityException or NotSupportedException or ArgumentException)
        {
            try { File.Delete(temp); } catch { /* best effort */ }
            return false;
        }
    }

    /// Rust parity: an unreadable file parses as empty (read_to_string
    /// .unwrap_or_default), so a locked user.dict can never crash the caller.
    public static UserDict Load(string? path = null)
    {
        TryLoad(out var dict, path);
        return dict;
    }

    /// Load with an honest failure signal for health probes: true when the
    /// file was read (or is absent), false when it exists but could not be
    /// read (locked / denied). <paramref name="dict"/> is always usable.
    public static bool TryLoad(out UserDict dict, string? path = null)
    {
        dict = new UserDict();
        path ??= DefaultPath;
        string text;
        try
        {
            text = File.ReadAllText(path);
        }
        catch (Exception ex) when (ex is FileNotFoundException or DirectoryNotFoundException)
        {
            return true; // absent = empty dictionary, same as Rust
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException
            or System.Security.SecurityException)
        {
            return false;
        }
        foreach (var (key, value) in ParseLines(text))
            dict.Upsert(key, value);
        return true;
    }

    /// Exact mirror of user_dict.rs::parse: trim the line (leading AND
    /// trailing whitespace, like Rust's str::trim), skip blanks and '/'
    /// comments, then split on the FIRST space. A line without a space is
    /// skipped; a leading-space key never reaches the split because the trim
    /// already removed it.
    static IEnumerable<(string Key, string Value)> ParseLines(string text)
    {
        foreach (var raw in text.Split('\n'))
        {
            var line = raw.Trim();
            if (line.Length == 0 || line.StartsWith('/'))
                continue; // comment / blank
            int sp = line.IndexOf(' ');
            if (sp < 0)
                continue; // no space at all — Rust's split_once returns None
            yield return (line[..sp], line[(sp + 1)..]);
        }
    }
}
