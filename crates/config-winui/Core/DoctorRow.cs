namespace AvroKeyboardConfig.Core;

/// One Doctor row: what was checked, its explicit status and the detail.
/// ActionLabel names the repair the row offers (same verbs as the old Home
/// rows); null when the row is informational. Top-level on purpose - the
/// XAML compiler cannot resolve a nested type as x:DataType.
public sealed record DoctorRow(string Key, string Title, Health.Status Status, string Detail,
    string? ActionLabel = null);
