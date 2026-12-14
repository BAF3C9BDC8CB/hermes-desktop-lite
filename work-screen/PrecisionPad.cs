using System.Globalization;
using System.Runtime.InteropServices;

namespace LiteControl;

// Read a precision touchpad's descriptor rather than assuming a vendor packet layout.
// The raw input device handle is local to this login. No exclusive hardware access.
internal sealed class PrecisionPad : IDisposable
{
    const ushort Digitizers = 13, Touchpad = 5, Desktop = 1, X = 0x30, Y = 0x31;
    const ushort ContactCount = 0x54, ContactId = 0x51, Tip = 0x42, Confidence = 0x47;
    [StructLayout(LayoutKind.Sequential)]
    struct Entry { public nint Handle; public uint Kind; }
    [StructLayout(LayoutKind.Explicit, Size = 64)]
    struct Caps
    {
        [FieldOffset(0)] public ushort Usage;
        [FieldOffset(2)] public ushort Page;
        [FieldOffset(4)] public ushort Bytes;
        [FieldOffset(48)] public ushort Values;
    }
    [StructLayout(LayoutKind.Explicit, Size = 72)]
    struct Value
    {
        [FieldOffset(0)] public ushort Page;
        [FieldOffset(6)] public ushort Link;
        [FieldOffset(12)] public byte IsRange;
        [FieldOffset(32)] public uint Exponent;
        [FieldOffset(36)] public uint Unit;
        [FieldOffset(40)] public int Min;
        [FieldOffset(44)] public int Max;
        [FieldOffset(48)] public int PhysicalMin;
        [FieldOffset(52)] public int PhysicalMax;
        [FieldOffset(56)] public ushort First;
        [FieldOffset(58)] public ushort Last;
        internal readonly bool Covers(ushort page, ushort usage) =>
            Page == page && (First == usage || (IsRange != 0 && First < usage && Last >= usage));
        internal readonly double UnitsPerMm(double fallbackMm)
        {
            int exp = (int)(Exponent & 15);
            if (exp > 7) exp -= 16;
            double unit = Unit switch { 0x11 => 10.0, 0x13 => 25.4, _ => 0 };
            double span = (PhysicalMax - (double)PhysicalMin) * Math.Pow(10, exp) * unit;
            if (span < 20 || span > 400) span = fallbackMm;
            return (Max - (double)Min) / span;
        }
    }
    [DllImport("user32")] static extern uint GetRawInputDeviceList([Out] Entry[]? list, ref uint count, uint size);
    [DllImport("user32")] static extern uint GetRawInputDeviceInfoW(nint device, uint command, nint data, ref uint size);
    [DllImport("hid")] static extern int HidP_GetCaps(nint data, out Caps caps);
    [DllImport("hid")] static extern int HidP_GetValueCaps(int type, [Out] Value[] values, ref ushort count, nint data);
    [DllImport("hid")] static extern int HidP_GetUsageValue(int type, ushort page, ushort link, ushort usage, out uint value, nint data, nint ptr, uint length);
    [DllImport("hid")] static extern int HidP_GetUsages(int type, ushort page, ushort link, [Out] ushort[] usage, ref uint count, nint data, nint ptr, uint length);

    readonly record struct Finger(ushort Link, double UnitsX, double UnitsY, int MaxX, int MaxY);
    internal readonly record struct Contact(uint Id, double Xmm, double Ymm, bool RightZone = false);
    readonly PadSettings? settings = PadSettings.Read();
    readonly nint data;
    readonly Finger[] fingers;
    readonly ushort[] switches = new ushort[24];
    readonly ushort bytes;
    internal readonly nint Handle;

    // The installed copy can use a user calibration without writing to a shared
    // install directory. Only a single speed value is accepted.
    internal static double InitialGain()
    {
        const double fallback = 12;
        if (Environment.ProcessPath is not { } executable) return fallback;
        var scale = new FileInfo(Path.ChangeExtension(executable, ".touchpad"));
        try
        {
            if (!scale.Exists) scale = new FileInfo(Path.Combine(
                Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "LiteCUA", "pointer.touchpad"));
            if (scale.Exists && scale.Length <= 32 && !scale.Attributes.HasFlag(FileAttributes.ReparsePoint) &&
                double.TryParse(File.ReadAllText(scale.FullName), NumberStyles.Float, CultureInfo.InvariantCulture,
                    out double value) && value is >= 3 and <= 32) return value;
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException) { return fallback; }
        return fallback;
    }

    PrecisionPad(nint handle, nint descriptor, ushort length, Finger[] contactLinks)
    {
        Handle = handle;
        data = descriptor;
        bytes = length;
        fingers = contactLinks;
    }

    static PrecisionPad? Open(nint handle)
    {
        const uint descriptor = 0x20000005;
        uint size = 0;
        if (GetRawInputDeviceInfoW(handle, descriptor, 0, ref size) != 0 || size is 0 or > 1048576) return null;
        var data = Marshal.AllocHGlobal((int)size);
        try
        {
            if (GetRawInputDeviceInfoW(handle, descriptor, data, ref size) == uint.MaxValue ||
                HidP_GetCaps(data, out var caps) < 0 || caps.Page != Digitizers || caps.Usage != Touchpad ||
                caps.Values is 0 or > 1024) return null;
            var values = new Value[caps.Values];
            if (HidP_GetValueCaps(0, values, ref caps.Values, data) < 0) return null;
            var fingers = new List<Finger>();
            foreach (var group in values.Where(v => v.Link != 0).GroupBy(v => v.Link))
            {
                if (!group.Any(v => v.Covers(Digitizers, ContactId))) continue;
                var x = group.FirstOrDefault(v => v.Covers(Desktop, X));
                var y = group.FirstOrDefault(v => v.Covers(Desktop, Y));
                if (x.Max > x.Min && y.Max > y.Min)
                    fingers.Add(new Finger(group.Key, x.UnitsPerMm(120), y.UnitsPerMm(75), x.Max, y.Max));
            }
            if (fingers.Count == 0) return null;
            var pad = new PrecisionPad(handle, data, caps.Bytes, fingers.ToArray());
            data = 0;
            return pad;
        }
        finally { if (data != 0) Marshal.FreeHGlobal(data); }
    }

    internal static PrecisionPad? Find()
    {
        uint count = 0;
        uint size = (uint)Marshal.SizeOf<Entry>();
        if (GetRawInputDeviceList(null, ref count, size) != 0 || count is 0 or > 4096) return null;
        var entries = new Entry[count];
        if (GetRawInputDeviceList(entries, ref count, size) == uint.MaxValue) return null;
        foreach (var entry in entries)
            if (entry.Kind == 2 && Open(entry.Handle) is { } pad) return pad;
        return null;
    }

    internal object Description => new { report_bytes = bytes, contact_slots = fingers.Length,
        x_units_per_mm = Math.Round(fingers[0].UnitsX, 2), y_units_per_mm = Math.Round(fingers[0].UnitsY, 2) };

    internal readonly record struct Frame(int Count, Contact First, Contact Second, bool Pressed, bool Lift = false, bool Invalid = false);

    bool GetContact(nint packet, Finger finger, out Contact contact, out bool lift)
    {
        contact = default;
        lift = false;
        bool ValueAt(ushort page, ushort link, ushort usage, out uint value) =>
            HidP_GetUsageValue(0, page, link, usage, out value, data, packet, bytes) >= 0;
        uint length = (uint)switches.Length;
        if (HidP_GetUsages(0, Digitizers, finger.Link, switches, ref length, data, packet, bytes) < 0 ||
            length > switches.Length) return false;
        var active = switches.AsSpan(0, (int)length);
        lift = !active.Contains(Tip);
        if (!active.Contains(Tip) || !active.Contains(Confidence) ||
            !ValueAt(Digitizers, finger.Link, ContactId, out var id) ||
            !ValueAt(Desktop, finger.Link, X, out var x) || !ValueAt(Desktop, finger.Link, Y, out var y)) return false;
        var zone = settings is { RightZone: true } s && x >= finger.MaxX * (1 - s.RightWidth / 100d)
            && y >= finger.MaxY * (1 - s.RightHeight / 100d);
        contact = new(id, x / finger.UnitsX, y / finger.UnitsY, zone);
        return true;
    }

    internal Frame Read(nint packet, int size)
    {
        if (size != bytes || HidP_GetUsageValue(0, Digitizers, 0, ContactCount, out var count, data, packet, bytes) < 0)
            return default;
        uint n = (uint)switches.Length;
        bool pressed = HidP_GetUsages(0, 9, 0, switches, ref n, data, packet, bytes) >= 0 &&
            n <= switches.Length && switches.AsSpan(0, (int)n).Contains((ushort)1);
        if (count is 0 or > 2 || count > fingers.Length) return new(0, default, default, pressed, false, count != 0);
        if (!GetContact(packet, fingers[0], out var first, out bool lift))
            return new(0, default, default, pressed, count == 1 && lift, !lift || count > 1);
        if (count == 1) return new(1, first, default, pressed);
        if (!GetContact(packet, fingers[1], out var second, out _) || first.Id == second.Id)
            return new(0, default, default, pressed, false, true);
        return first.Id < second.Id ? new(2, first, second, pressed) : new(2, second, first, pressed);
    }

    public void Dispose() => Marshal.FreeHGlobal(data);
}
