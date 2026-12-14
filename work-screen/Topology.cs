using System.ComponentModel;
using System.Runtime.InteropServices;
using LiteControl;
using static LiteControl.Problem;

namespace ScreenLab;

// Use the same Windows display paths as Settings. Only the adapter registered
// by this installation may change. Never select a screen by its ordinal.
internal static partial class Topology
{
    const uint All = 1, Active = 2, Invalid = 0xffffffff;
    [StructLayout(LayoutKind.Sequential)]
    struct Adapter { public uint Low; public int High; }
    [StructLayout(LayoutKind.Sequential)]
    struct Source { public Adapter Adapter; public uint Id, Mode, Status; }
    [StructLayout(LayoutKind.Sequential)]
    struct Target
    {
        public Adapter Adapter;
        public uint Id, Mode, Technology, Rotation, Scaling, Numerator, Denominator, Scan, Available, Status;
    }
    [StructLayout(LayoutKind.Sequential)]
    struct Path { public Source Source; public Target Target; public uint Flags; }
    [StructLayout(LayoutKind.Explicit, Size = 64)]
    struct Mode
    {
        [FieldOffset(0)] public uint Kind;
        [FieldOffset(4)] public uint Id;
        [FieldOffset(8)] public Adapter Adapter;
        [FieldOffset(16)] public uint Width;
        [FieldOffset(20)] public uint Height;
        [FieldOffset(24)] public uint PixelFormat;
        [FieldOffset(28)] public int X;
        [FieldOffset(32)] public int Y;
    }
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    struct Name
    {
        public uint Kind, Size;
        public Adapter Adapter;
        public uint Id;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 128)] public string? Text;
    }
    [DllImport("user32")] static extern int GetDisplayConfigBufferSizes(uint flags, out uint paths, out uint modes);
    [DllImport("user32")] static extern int QueryDisplayConfig(uint flags, ref uint count, [Out] Path[] paths, ref uint n, [Out] Mode[] modes, nint topology);
    [DllImport("user32")] static extern int DisplayConfigGetDeviceInfo(ref Name name);
    [DllImport("user32")] static extern int SetDisplayConfig(uint count, [In] Path[] paths, uint n, [In] Mode[] modes, uint flags);

    static void Expect(int result)
    {
        if (result != 0) throw new Win32Exception(result);
    }
    static (Path[] paths, Mode[] modes) Read(uint flags)
    {
        for (int attempt = 0; attempt < 5; attempt++)
        {
            Expect(GetDisplayConfigBufferSizes(flags, out uint count, out uint n));
            var paths = new Path[count]; var modes = new Mode[n];
            int rc = QueryDisplayConfig(flags, ref count, paths, ref n, modes, 0);
            if (rc == 122) continue;
            Expect(rc);
            return (paths[..(int)count], modes[..(int)n]);
        }
        throw new Win32Exception(122);
    }
    static string DeviceName(Adapter adapter, uint id, uint kind)
    {
        var request = new Name { Adapter = adapter, Id = id, Kind = kind, Size = kind == 4 ? 276u : 84u };
        Expect(DisplayConfigGetDeviceInfo(ref request));
        return request.Text ?? "";
    }
    static bool Ours(Path path, string instance) => Match(path, instance) is "adapter" or "parent";
    static string GdiName(Path path) => DeviceName(path.Source.Adapter, path.Source.Id, 1);
    internal static bool IsOwned(Screen screen, string instance) =>
        !screen.Primary && Read(Active).paths.Any(p => Ours(p, instance) && GdiName(p) == screen.DeviceName);

    static void Apply(Path[] paths, Mode[] modes, bool save, bool validateOnly = false)
    {
        const uint supplied = 0x20, validate = 0x40, apply = 0x80, saveToDatabase = 0x200, allowChanges = 0x400;
        int Set(uint f) => SetDisplayConfig((uint)paths.Length, paths, (uint)modes.Length, modes, supplied | allowChanges | f);
        Expect(Set(validate));
        if (validateOnly) return;
        Expect(Set(apply | (save ? saveToDatabase : 0u)));
    }
    static void SetEnabled(string instance, bool enable, Action? changed = null)
    {
        var (paths, modes) = Read(Active);
        var original = paths.Where(p => !Ours(p, instance)).ToArray();
        Check(original.Length > 0, "missing_physical_display", "Will not disable the only active screen");
        var managed = paths.Where(p => Ours(p, instance)).ToArray();
        if (!enable && managed.Length == 0) return;
        Check(managed.Length <= 1, "display_ambiguous", "Unexpected number of managed outputs");
        if (managed.Length == 1 && !original.Any(p => GdiName(p) == GdiName(managed[0])))
        {
            Check(GdiName(managed[0]) != Screen.PrimaryScreen?.DeviceName, "display_primary", "Move your primary display back first");
            if (enable) return;
        }
        var keep = new List<Mode>();
        var indices = new Dictionary<uint, uint>();
        uint CopyMode(uint idx)
        {
            if (idx == Invalid) return idx;
            if (indices.TryGetValue(idx, out uint existing)) return existing;
            indices[idx] = (uint)keep.Count; keep.Add(modes[idx]); return indices[idx];
        }
        var selected = new List<Path>();
        foreach (var path in original)
        {
            var p = path;
            p.Source.Mode = CopyMode(path.Source.Mode); p.Target.Mode = CopyMode(path.Target.Mode);
            selected.Add(p);
        }
        if (enable)
        {
            var candidates = Read(All).paths.Where(p => p.Target.Available != 0 && Ours(p, instance)
                && !Used(p, original)).ToArray();
            Check(candidates.Length > 0, "display_not_ready", "The installed display is unavailable");
            Check(candidates.Select(p => (p.Target.Adapter, p.Target.Id)).Distinct().Count() == 1,
                "display_ambiguous", "Multiple virtual targets match the driver.");
            // Validate each layout without changing the desktop. Apply only the first success.
            Win32Exception? last = null;
            int right = Screen.AllScreens.Max(s => s.Bounds.Right);
            foreach (var size in new[] { (1920u, 1080u), (1280u, 720u) })
            foreach (var candidate in candidates)
            {
                var p = candidate;
                p.Flags = 1; p.Source.Status = 0; p.Target.Status = 0;
                p.Source.Mode = (uint)keep.Count; p.Target.Mode = Invalid;
                p.Target.Rotation = 1; p.Target.Scaling = 128;
                p.Target.Numerator = p.Target.Denominator = p.Target.Scan = 0;
                var mode = new Mode { Kind = 1, Id = p.Source.Id, Adapter = p.Source.Adapter,
                    Width = size.Item1, Height = size.Item2, PixelFormat = 4, X = right, Y = 0 };
                var layout = selected.Append(p).ToArray();
                var settings = keep.Append(mode).ToArray();
                try { Apply(layout, settings, false, true); }
                catch (Win32Exception e) { last = e; continue; }
                Apply(layout, settings, false);
                changed?.Invoke();
                return;
            }
            throw last ?? new Win32Exception(87);
        }
        // Do not save a temporary extension into the user's startup layout.
        Apply(selected.ToArray(), keep.ToArray(), true);
    }
    // The compatibility driver can enumerate a new 800x600 monitor at sign-in.
    // Only reclaim an unused, independently attached output owned by this install.
    internal static async Task CloseIdleDisplay(bool smallOnly = false)
    {
        if (SystemInformation.TerminalServerSession || !VirtualDisplay.UsesCompatibilityDriver ||
            VirtualDisplay.Instance is not string id) return;
        var active = Read(Active).paths;
        var owned = active.Where(p => Ours(p, id)).ToArray();
        if (owned.Length != 1 || Used(owned[0], active.Where(p => !Ours(p, id)).ToArray())) return;
        var display = Screen.AllScreens.FirstOrDefault(s => !s.Primary && s.DeviceName == GdiName(owned[0]));
        if (display == null || (smallOnly && display.Bounds.Width >= 1280 && display.Bounds.Height >= 720)
            || !Win.EmptyDisplay(display)) return;
        await Hide(id);
    }
    // DisplayConfig can publish a new output before DWM has composed even one
    // frame. Sample two narrow strips locally, without inspecting application UI.
    static bool HasDesktopPixels(Rectangle bounds)
    {
        if (bounds.Width <= 0 || bounds.Height < 2) return false;
        using var probe = new Bitmap(bounds.Width, 2);
        using (var g = Graphics.FromImage(probe))
        {
            var line = new Size(bounds.Width, 1);
            g.CopyFromScreen(bounds.Left, bounds.Top + bounds.Height / 2, 0, 0, line);
            g.CopyFromScreen(bounds.Left, bounds.Bottom - 2, 0, 1, line);
        }
        for (int x = 0; x < bounds.Width; x += 8)
            if ((probe.GetPixel(x, 0).ToArgb() & 0xffffff) != 0 ||
                (probe.GetPixel(x, 1).ToArgb() & 0xffffff) != 0) return true;
        return false;
    }

    internal static async Task<Screen> Open(string instance, Action changed)
    {
        await CloseIdleDisplay(smallOnly: true);
        for (int i = 0; i < 30; i++)
        {
            try
            {
                SetEnabled(instance, true, changed);
                break;
            }
            catch (Problem e) when (e.Code == "display_not_ready" && i < 29) { await Task.Delay(300); }
        }
        Rectangle? readyArea = null;
        int darkFrames = 0;
        for (int i = 0; i < 30; i++)
        {
            await Task.Delay(200);
            var display = Screen.AllScreens.FirstOrDefault(s => IsOwned(s, instance));
            if (display == null || Screen.AllScreens.Any(s => s.DeviceName != display.DeviceName &&
                s.Bounds.IntersectsWith(display.Bounds)))
            {
                readyArea = null;
                darkFrames = 0;
                continue;
            }
            // Allow a genuinely black wallpaper. Never hand a transient
            // display layout to the window mover.
            bool ready;
            try { ready = HasDesktopPixels(display.Bounds) || ++darkFrames >= 15; }
            catch (Win32Exception) { ready = false; }
            if (ready && readyArea == display.Bounds) return display;
            readyArea = ready ? display.Bounds : null;
        }
        throw new Problem("display_not_ready", "Windows did not extend the work screen");
    }
    internal static async Task Hide(string instance)
    {
        SetEnabled(instance, false);
        for (int i = 0; i < 24; i++)
        {
            if (!Read(Active).paths.Any(p => Ours(p, instance))) return;
            await Task.Delay(200);
        }
        throw new Problem("display_busy", "The display is still active");
    }
}
