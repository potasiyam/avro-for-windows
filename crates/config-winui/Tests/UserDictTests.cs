using AvroKeyboardConfig.Core;
using Xunit;

namespace AvroKeyboardConfig.Core.Tests;

/// The user.dict format contract — byte-compatible with the Rust
/// user_dict.rs and the bundled autodict.dct layout.
public class UserDictTests
{
    [Theory]
    [InlineData("ami amI", "ami", "amI")]
    [InlineData("key value with spaces", "key", "value with spaces")]
    public void Splits_on_the_first_space_only(string line, string key, string value)
    {
        var dict = new UserDict();
        Assert.Equal(1, dict.ImportText(line));
        Assert.Equal((key, value), (dict.Entries[0].Key, dict.Entries[0].Value));
    }

    [Theory]
    [InlineData("/ comment line")]
    [InlineData("")]
    [InlineData("nospace")]
    [InlineData(" leading")]
    public void Skips_comments_blanks_and_keyless_lines(string line)
    {
        var dict = new UserDict();
        dict.ImportText(line + "\n");
        Assert.Equal(0, dict.Count);
    }

    [Fact]
    public void Crlf_and_multiline_input_parse()
    {
        var dict = new UserDict();
        Assert.Equal(2, dict.ImportText("a b\r\nc d\r\n"));
        Assert.Equal(["a", "c"], dict.Entries.Select(e => e.Key).ToArray());
    }

    [Fact]
    public void Upsert_inserts_new_and_replaces_existing_in_place()
    {
        var dict = new UserDict();
        Assert.True(dict.Upsert("ami", "আমি"));
        Assert.True(dict.Upsert("bhalo", "ভালো"));
        Assert.False(dict.Upsert("ami", "আমি২")); // replace, keeps position
        Assert.Equal(2, dict.Count);
        Assert.Equal("আমি২", dict.Entries[0].Value);
        Assert.Equal("bhalo", dict.Entries[1].Key);
    }

    [Fact]
    public void Remove_is_exact_key_case_sensitive()
    {
        var dict = new UserDict();
        dict.Upsert("Ami", "আমি");
        Assert.False(dict.Remove("ami")); // case differs
        Assert.True(dict.Remove("Ami"));
        Assert.False(dict.Remove("Ami")); // gone
    }

    [Fact]
    public void Import_counts_only_new_entries()
    {
        var dict = new UserDict();
        dict.Upsert("ami", "আমি");
        Assert.Equal(1, dict.ImportText("ami আমিx\nbhalo ভালো\n"));
        Assert.Equal(2, dict.Count);
        Assert.Equal("আমিx", dict.Entries[0].Value); // last-write-wins on value
    }

    [Fact]
    public void File_string_round_trips_through_import()
    {
        var dict = new UserDict();
        dict.Upsert("ami", "আমি");
        dict.Upsert("govt", "গভর্নমেন্ট office");
        var clone = new UserDict();
        Assert.Equal(2, clone.ImportText(dict.ToFileString()));
        Assert.Equal(dict.Entries, clone.Entries);
    }

    [Fact]
    public void Save_writes_utf8_without_bom_and_loads_back()
    {
        string path = Path.Combine(Path.GetTempPath(), $"avro_cs_tests_{Guid.NewGuid():N}.dict");
        try
        {
            var dict = new UserDict();
            dict.Upsert("ami", "আমি");
            dict.Save(path);
            byte[] head = File.ReadAllBytes(path);
            Assert.False(head.Length >= 3 && head[0] == 0xEF && head[1] == 0xBB && head[2] == 0xBF);
            var loaded = UserDict.Load(path);
            Assert.Equal(dict.Entries, loaded.Entries);
        }
        finally
        {
            File.Delete(path);
        }
    }

    [Theory]
    [InlineData("  ami আমি", "ami", "আমি")]
    [InlineData("\tami আমি\t", "ami", "আমি")]
    [InlineData("ami আমি   ", "ami", "আমি")]
    [InlineData("ami  আমি", "ami", " আমি")] // only the FIRST space splits
    public void Trims_the_line_like_the_rust_parser(string line, string key, string value)
    {
        // user_dict.rs::parse trims the raw line before split_once(' '), so a
        // leading-space key or a trailing-space value never survives.
        var dict = new UserDict();
        dict.ImportText(line + "\n");
        Assert.Equal(1, dict.Count);
        Assert.Equal((key, value), (dict.Entries[0].Key, dict.Entries[0].Value));
    }

    [Theory]
    [InlineData("ami ")] // trimmed to a keyless line
    [InlineData("   / comment")]
    [InlineData("\t")]
    public void Trimmed_blank_comment_and_keyless_lines_are_skipped(string line)
    {
        var dict = new UserDict();
        dict.ImportText(line + "\n");
        Assert.Equal(0, dict.Count);
    }

    [Fact]
    public void Save_reports_a_locked_file_instead_of_throwing_and_keeps_the_old_content()
    {
        string path = Path.Combine(Path.GetTempPath(), $"avro_cs_tests_{Guid.NewGuid():N}.dict");
        try
        {
            File.WriteAllText(path, "old পুরনো\n");
            var dict = new UserDict();
            dict.Upsert("new", "নতুন");
            using (var hold = new FileStream(path, FileMode.Open, FileAccess.ReadWrite, FileShare.None))
            {
                Assert.False(dict.Save(path)); // no throw, honest false
            }
            Assert.Equal("old পুরনো\n", File.ReadAllText(path)); // untouched
        }
        finally
        {
            File.Delete(path);
        }
    }

    [Fact]
    public void Save_leaves_no_temp_file_behind()
    {
        string dir = Path.Combine(Path.GetTempPath(), $"avro_cs_tests_{Guid.NewGuid():N}");
        Directory.CreateDirectory(dir);
        try
        {
            string path = Path.Combine(dir, "user.dict");
            var dict = new UserDict();
            dict.Upsert("ami", "আমি");
            Assert.True(dict.Save(path));
            Assert.Equal("user.dict", Path.GetFileName(Assert.Single(Directory.GetFiles(dir))));
        }
        finally
        {
            Directory.Delete(dir, recursive: true);
        }
    }

    [Fact]
    public void Load_of_a_locked_file_returns_empty_without_throwing()
    {
        string path = Path.Combine(Path.GetTempPath(), $"avro_cs_tests_{Guid.NewGuid():N}.dict");
        try
        {
            File.WriteAllText(path, "ami আমি\n");
            using var hold = new FileStream(path, FileMode.Open, FileAccess.ReadWrite, FileShare.None);
            Assert.Equal(0, UserDict.Load(path).Count); // Rust parity: unreadable = empty
            Assert.False(UserDict.TryLoad(out var probed, path)); // the probe can say so
            Assert.Equal(0, probed.Count);
        }
        finally
        {
            File.Delete(path);
        }
    }

    [Fact]
    public void Load_missing_file_returns_empty_dict()
    {
        var loaded = UserDict.Load(Path.Combine(Path.GetTempPath(), "no_such_dict_file_404.dict"));
        Assert.Equal(0, loaded.Count);
    }
}
