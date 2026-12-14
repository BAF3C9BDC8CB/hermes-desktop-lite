using System.ComponentModel;
using System.Runtime.InteropServices;
using System.Text;
using LiteControl;

namespace ScreenLab;

internal static partial class Topology
{
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    struct TargetName
    {
        public uint Kind, Size;
        public Adapter Adapter;
        public uint Id, Flags, Technology;
        public ushort Manufacturer, Product;
        public uint Connector;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 64)] public string? Friendly;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 128)] public string? Monitor;
    }
    [DllImport("user32", EntryPoint = "DisplayConfigGetDeviceInfo")]
    static extern int GetTarget(ref TargetName name);
    [DllImport("cfgmgr32", CharSet = CharSet.Unicode)]
    static extern uint CM_Locate_DevNodeW(out uint node, string id, uint flags);
    [DllImport("cfgmgr32")] static extern uint CM_Get_Parent(out uint parent, uint child, uint flags);
    [DllImport("cfgmgr32")] static extern uint CM_Get_DevNode_Status(out uint status, out uint problem, uint node, uint flags);
    [DllImport("cfgmgr32", CharSet = CharSet.Unicode)]
    static extern uint CM_Get_Device_IDW(uint node, StringBuilder id, uint size, uint flags);

    static string InstanceId(string? path)
    {
        string[]? parts = path?.Replace('/', '\\').Split('#');
        if (parts == null || parts.Length < 4 || parts[0].Length < 5) return "";
        if (!(parts[0].StartsWith(@"\\?\") || parts[0].StartsWith(@"\\.\") || parts[0].StartsWith(@"\??\"))) return "";
        return string.Join("\\", parts[0][4..], parts[1], parts[2]);
    }

    // Some indirect outputs are routed through a graphics adapter. The display
    // target's own PnP parent can still identify the exact Lite driver instance.
    static string Parent(Path path)
    {
        var req = new TargetName { Kind = 2, Size = (uint)Marshal.SizeOf<TargetName>(),
            Adapter = path.Target.Adapter, Id = path.Target.Id };
        if (GetTarget(ref req) != 0) return "";
        var id = InstanceId(req.Monitor);
        if (id.Length == 0 || CM_Locate_DevNodeW(out uint node, id, 0) != 0 ||
            CM_Get_Parent(out uint parent, node, 0) != 0) return "";
        var text = new StringBuilder(256);
        return CM_Get_Device_IDW(parent, text, 256, 0) == 0 ? text.ToString() : "";
    }
    static string Match(Path path, string instance)
    {
        if (instance.Length == 0) return "none";
        try
        {
            if (InstanceId(DeviceName(path.Target.Adapter, 0, 4)).Equals(instance, StringComparison.OrdinalIgnoreCase))
                return "adapter";
        }
        catch (Win32Exception)
        {
            if (Parent(path).Equals(instance, StringComparison.OrdinalIgnoreCase)) return "parent";
            if ((path.Flags & 1) != 0) throw;
            return "unknown";
        }
        return Parent(path).Equals(instance, StringComparison.OrdinalIgnoreCase) ? "parent" : "none";
    }

    static bool Used(Path p, Path[] original) =>
        original.Any(o => o.Source.Adapter.Equals(p.Source.Adapter) && o.Source.Id == p.Source.Id);

    internal sealed record RouteInfo(string Source, string Target, uint Technology, bool Active, bool Available,
        string Match, bool SourceBusy, bool Candidate);
    internal sealed record Report(string State, string Hint, string? Instance, uint? ProblemCode,
        bool Started, bool Remote, int Build, string Version, string? DriverVersion, int? Win32,
        [property: System.Text.Json.Serialization.JsonIgnore] RouteInfo[] AllPaths)
    {
        public bool CanRestart => Build >= 19041 && !Remote &&
            State is "no_output" or "target_offline" or "device_problem" &&
            AllPaths.Any(p => p.Active) && !AllPaths.Any(p => p.Active && p.Match != "none");
        public bool CanRepair => CanRestart && VirtualDisplay.NeedsCompatibilityDriver;
        public int PathCount => AllPaths.Length;
        // QDC_ALL_PATHS can contain hundreds of inactive source/target combinations.
        public RouteInfo[] Paths => AllPaths.Where(p => p.Active || p.Available || p.Match != "none")
            .OrderByDescending(p => p.Candidate).ThenByDescending(p => p.Active)
            .ThenByDescending(p => p.Match != "none").Take(16).ToArray();
        public string Summary => $"{State}; Windows {Build}; driver={DriverVersion ?? "missing"}, problem={ProblemCode?.ToString() ?? "unknown"}, " +
            $"matched={AllPaths.Count(p => p.Match is "adapter" or "parent")}, " +
            $"available={AllPaths.Count(p => p.Available && p.Match is "adapter" or "parent")}, eligible={AllPaths.Count(p => p.Candidate)}. {Hint}";
    }

    static string Key(Adapter a, uint id) => $"{a.High:x8}{a.Low:x8}/{id}";
    internal static Report Diagnose()
    {
        string? instance = VirtualDisplay.Instance;
        uint? problemCode = null;
        bool started = false, remote = SystemInformation.TerminalServerSession;
        int build = Environment.OSVersion.Version.Build;
        if (instance != null && CM_Locate_DevNodeW(out uint dev, instance, 0) == 0 &&
            CM_Get_DevNode_Status(out uint status, out uint problem, dev, 0) == 0)
        {
            started = (status & 8) != 0;
            problemCode = problem;
        }
        Report Result(string state, string hint, RouteInfo[] paths, int? error = null) =>
            new(state, hint, instance, problemCode, started, remote, build, Request.Version, VirtualDisplay.DriverVersion, error, paths);
        try
        {
            string id = instance ?? "";
            var active = Read(Active).paths;
            var original = active.Where(p => !Ours(p, id)).ToArray();
            var paths = Read(All).paths.Select(p =>
            {
                string match = Match(p, id);
                bool used = Used(p, original);
                return new RouteInfo(Key(p.Source.Adapter, p.Source.Id), Key(p.Target.Adapter, p.Target.Id),
                    p.Target.Technology, (p.Flags & 1) != 0, p.Target.Available != 0, match, used,
                    p.Target.Available != 0 && (match is "adapter" or "parent") && !used);
            }).ToArray();
            var owned = paths.Where(p => p.Match is "adapter" or "parent").ToArray();
            if (instance == null) return Result("driver_required", "Install the work display driver in Lite settings.", paths);
            if (owned.Where(p => p.Available || p.Active).Select(p => p.Target).Distinct().Skip(1).Any())
                return Result("display_ambiguous", "Multiple virtual outputs match this driver.", paths);
            if (owned.Any(p => p.Active && !p.SourceBusy))
                return Result("active", "The virtual output is active.", paths);
            if (problemCode == null) return Result("device_missing", "The registered device is not present. Check the installation.", paths);
            if (!started || problemCode != 0) return Result("device_problem", "Check the virtual driver in Device Manager.", paths);
            if (owned.Length == 0 && paths.Any(p => p.Match == "unknown"))
                return Result("identity_unknown", "Windows could not identify a display adapter.", paths);
            if (owned.Length == 0) return Result("no_output", VirtualDisplay.NeedsCompatibilityDriver && !remote
                ? "Use Check display in Lite settings to install the Windows 10 compatible driver."
                : "No path matches the installed driver. Check Lite settings on the console.", paths);
            if (!owned.Any(p => p.Available)) return Result("target_offline", "Windows reports the virtual target as unavailable.", paths);
            if (original.Length == 0 || !owned.Any(p => p.Candidate))
                return Result("source_busy", "No independent display source. Check the Windows display layout.", paths);
            return Result("ready", "A candidate exists. Start the work screen to verify activation.", paths);
        }
        catch (Win32Exception ex)
        {
            return Result("query_failed", "Could not read Windows display paths. Check the interactive desktop.", [], ex.NativeErrorCode);
        }
    }
}
