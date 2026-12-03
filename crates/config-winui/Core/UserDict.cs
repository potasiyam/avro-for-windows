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

    public void Save(string? path = null)
    {
        path ??= DefaultPath;
        Directory.CreateDirectory(Path.GetDirectoryName(path)!);
        // UTF-8 without BOM — byte-identical to Rust's fs::write(String).
        File.WriteAllText(path, ToFileString(), new System.Text.UTF8Encoding(false));
    }

    public static UserDict Load(string? path = null)
    {
        var dict = new UserDict();
        path ??= DefaultPath;
        if (!File.Exists(path)) return dict;
        foreach (var (key, value) in ParseLines(File.ReadAllText(path)))
            dict.Upsert(key, value);
        return dict;
    }

    static IEnumerable<(string Key, string Value)> ParseLines(string text)
    {
        foreach (var raw in text.Split('\n'))
        {
            var line = raw.TrimEnd('\r');
            if (line.Length == 0 || line.StartsWith('/'))
                continue; // comment / blank
            int sp = line.IndexOf(' ');
            if (sp <= 0)
                continue; // no key or no value — skip (Rust skips non-"k v" lines)
            yield return (line[..sp], line[(sp + 1)..]);
        }
    }
}
