using System.Runtime.InteropServices;

namespace LiteControl;

internal readonly record struct PadSettings(bool Active, bool Tap, bool Pan, bool Reverse, bool RightZone,
    bool TapDrag, bool TwoTap, uint Speed, uint RightWidth = 50, uint RightHeight = 30)
{
    [StructLayout(LayoutKind.Sequential)]
    struct Parameters
    {
        public uint Version, MaxContacts, Legacy, State, Settings, Sensitivity, Speed, Feedback, Force, RightWidth, RightHeight;
    }

    [DllImport("user32", SetLastError = true)]
    static extern bool SystemParametersInfoW(uint action, uint size, ref Parameters data, uint flags);

    internal static PadSettings? Read()
    {
        if (!OperatingSystem.IsWindowsVersionAtLeast(10, 0, 26100)) return null;
        var v = new Parameters { Version = 1 };
        if (!SystemParametersInfoW(0xae, (uint)Marshal.SizeOf<Parameters>(), ref v, 0)) return null;
        return new((v.State & 0x19) == 0x19, (v.Settings & 4) != 0, (v.Settings & 128) != 0,
            (v.Settings & 512) != 0, (v.Settings & 32) != 0, (v.Settings & 8) != 0, (v.Settings & 16) != 0, v.Speed,
            v.RightWidth == 0 ? 50 : v.RightWidth, v.RightHeight == 0 ? 30 : v.RightHeight);
    }

    internal static bool Available(bool explicitRequest)
    {
        if (!(Read()?.Active ?? explicitRequest)) return false;
        using var device = PrecisionPad.Find();
        return device != null;
    }
}
