using Microsoft.Win32;
using System.ComponentModel;
using System.Diagnostics;
using System.IO.Compression;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Security.Principal;
using System.Text;

namespace ScreenLab;

// Admin processes only manage this exact package. Display changes,
// automation and preview run in the interactive user's normal process.
internal static class VirtualDisplay
{
    sealed record Package(string Version, string Archive, string Digest);
    static readonly Package Current = new("26.12.3", "VirtualDisplayDriver-x64.Driver.Only.zip",
        "9238068C6288E05445381E7BFB111D71E1A554D44F5F9293D5156D181C83C066");
    static readonly Package Win10 = new("24.12.24", "Signed-Driver-v24.12.24-x64.zip",
        "F93E7CE3D640C83C419B1B72D2C83B2D8E34D83E8B7BA11F3328A40D2DA82FA4");
    static Package Preferred => Environment.OSVersion.Version.Build < 22000 ? Win10 : Current;
    static Package? Registered(RegistryKey? key)
    {
        var hash = key?.GetValue("Package") as string;
        return hash == Current.Digest ? Current : hash == Win10.Digest ? Win10 : null;
    }
    static Package? Existing()
    {
        using var key = Registry.LocalMachine.OpenSubKey(Key);
        return Registered(key);
    }
    internal static string? DriverVersion => Existing()?.Version;
    internal static bool NeedsCompatibilityDriver => Preferred == Win10 && Existing() == Current;
    internal static bool UsesCompatibilityDriver => Existing() == Win10;
    const string Config = @"C:\VirtualDisplayDriver";
    const string Device = @"Root\MttVDD";
    const string Key = @"SOFTWARE\HermesDesktopLite\WorkDisplay";
    static readonly Guid DisplayClass = new("4d36e968-e325-11ce-bfc1-08002be10318");
    static readonly string[] Files = ["MttVDD.inf", "MttVDD.dll", "MttVDD.cat", "vdd_settings.xml"];
    internal static string? Instance
    {
        get
        {
            using var key = Registry.LocalMachine.OpenSubKey(Key);
            return Registered(key) != null ? key!.GetValue("Instance") as string : null;
        }
    }
    static bool Installed() => Directory.EnumerateDirectories(Path.Combine(Environment.SystemDirectory,
        "DriverStore", "FileRepository"), "mttvdd.inf_*").Any();
    static ZipArchive Verified(Package package)
    {
        byte[] data = File.ReadAllBytes(Path.Combine(AppContext.BaseDirectory, package.Archive));
        Native.Require(Convert.ToHexString(SHA256.HashData(data)) == package.Digest, "工作屏驱动包校验失败");
        return new ZipArchive(new MemoryStream(data));
    }
    internal static async Task Manage(string operation)
    {
        bool remove = operation == "remove";
        if (operation != "install") Native.Require(Instance != null, "未找到由 Lite 安装的驱动");
        else
        {
            if (Instance != null) return;
            Native.Require(!Directory.Exists(Config) && !Installed(), "检测到其它虚拟显示驱动配置");
        }
        using var check = Verified(Existing() ?? Preferred);
        using var child = Process.Start(new ProcessStartInfo(Environment.ProcessPath!,
            $"--manage-display {Environment.ProcessId} {operation}")
        {
            Verb = "runas",
            UseShellExecute = true,
            WindowStyle = ProcessWindowStyle.Hidden
        }) ?? throw new InvalidOperationException("管理员进程启动失败");
        await child.WaitForExitAsync();
        Native.Require(child.ExitCode == 0 && (Instance == null) == remove, $"工作屏驱动操作失败  0x{child.ExitCode:X8}");
    }

    [StructLayout(LayoutKind.Sequential)]
    struct DeviceData { public int Size; public Guid Class; public uint Instance; public nuint Reserved; }
    [DllImport("kernel32", SetLastError = true, CharSet = CharSet.Unicode)]
    static extern bool CreateDirectoryW(string path, nint attrs);
    [DllImport("setupapi", SetLastError = true, CharSet = CharSet.Unicode)]
    static extern bool SetupCopyOEMInfW(string inf, string? media, int mediaType, int style, StringBuilder name, int length, nint lengthOut, nint component);
    [DllImport("setupapi", SetLastError = true)]
    static extern nint SetupDiCreateDeviceInfoList(ref Guid deviceClass, nint parent);
    [DllImport("setupapi", SetLastError = true, CharSet = CharSet.Unicode)]
    static extern bool SetupDiCreateDeviceInfoW(nint set, string name, ref Guid cls, string? desc, nint parent, int flags, ref DeviceData dev);
    [DllImport("setupapi", SetLastError = true, CharSet = CharSet.Unicode)]
    static extern bool SetupDiSetDeviceRegistryPropertyW(nint set, ref DeviceData dev, int prop, byte[] data, int length);
    [DllImport("setupapi", SetLastError = true)]
    static extern bool SetupDiCallClassInstaller(int action, nint set, ref DeviceData dev);
    [DllImport("setupapi")] static extern bool SetupDiDestroyDeviceInfoList(nint set);
    [DllImport("newdev", SetLastError = true, CharSet = CharSet.Unicode)]
    static extern bool UpdateDriverForPlugAndPlayDevicesW(nint parent, string hardware, string inf, int flags, out bool reboot);
    [DllImport("newdev", SetLastError = true, CharSet = CharSet.Unicode)]
    static extern bool DiUninstallDriverW(nint parent, string inf, int flags, out bool reboot);
    static void Ensure(bool ok) { if (!ok) throw new Win32Exception(Marshal.GetLastWin32Error()); }

    [DllImport("setupapi", SetLastError = true, CharSet = CharSet.Unicode)]
    static extern bool SetupDiGetDeviceInstanceIdW(nint set, ref DeviceData dev, StringBuilder id, int size, nint required);
    [DllImport("setupapi", SetLastError = true, CharSet = CharSet.Unicode)]
    static extern bool SetupDiOpenDeviceInfoW(nint set, string instance, nint parent, uint flags, ref DeviceData dev);
    [DllImport("setupapi", SetLastError = true, CharSet = CharSet.Unicode)]
    static extern bool SetupDiGetDeviceRegistryPropertyW(nint set, ref DeviceData dev, uint property, out uint type, byte[] data, int length, out int size);

    static void InstallDevice(string inf, string published, Package package)
    {
        var cls = DisplayClass;
        var set = SetupDiCreateDeviceInfoList(ref cls, 0);
        Ensure(set != -1);
        try
        {
            var dev = new DeviceData { Size = Marshal.SizeOf<DeviceData>() };
            Ensure(SetupDiCreateDeviceInfoW(set, "Display", ref cls, null, 0, 1, ref dev));
            byte[] ids = Encoding.Unicode.GetBytes(Device + "\0\0");
            Ensure(SetupDiSetDeviceRegistryPropertyW(set, ref dev, 1, ids, ids.Length));
            Ensure(SetupDiCallClassInstaller(0x19, set, ref dev));
            try
            {
                Ensure(UpdateDriverForPlugAndPlayDevicesW(0, Device, inf, 0, out var reboot));
                if (reboot) throw new Win32Exception(3010);
                var id = new StringBuilder(512);
                Ensure(SetupDiGetDeviceInstanceIdW(set, ref dev, id, id.Capacity, 0));
                using var key = Registry.LocalMachine.CreateSubKey(Key);
                key.SetValue("Instance", id.ToString());
                key.SetValue("Inf", Path.GetFileName(published));
                key.SetValue("Package", package.Digest);
            }
            catch { Ensure(SetupDiCallClassInstaller(5, set, ref dev)); throw; }
        }
        finally { SetupDiDestroyDeviceInfoList(set); }
    }
    static void DeletePackage(string published)
    {
        for (int i = 0; i < 5; i++)
        {
            if (DiUninstallDriverW(0, published, 0, out var reboot))
            {
                if (reboot) throw new Win32Exception(3010);
                return;
            }
            int err = Marshal.GetLastWin32Error();
            if (!Installed()) return;
            if (i == 4) throw new Win32Exception(err);
            Thread.Sleep(650);
        }
    }
    static void Restart(ZipArchive zip)
    {
        var instance = Instance ?? throw new Win32Exception(1168);
        using var key = Registry.LocalMachine.OpenSubKey(Key)!;
        var inf = key.GetValue("Inf") as string ?? "";
        Native.Require(System.Text.RegularExpressions.Regex.IsMatch(inf, @"\Aoem[0-9]+\.inf\z", System.Text.RegularExpressions.RegexOptions.IgnoreCase)
            && Matches(Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.Windows), "INF", inf), zip.GetEntry("MttVDD.inf")!), "Driver package changed");
        var cls = DisplayClass;
        var set = SetupDiCreateDeviceInfoList(ref cls, 0); Ensure(set != -1);
        try
        {
            var dev = new DeviceData { Size = Marshal.SizeOf<DeviceData>() };
            Ensure(SetupDiOpenDeviceInfoW(set, instance, 0, 0, ref dev));
            byte[] hardware = new byte[4096];
            Ensure(SetupDiGetDeviceRegistryPropertyW(set, ref dev, 1, out _, hardware, hardware.Length, out var count));
            Native.Require(Encoding.Unicode.GetString(hardware, 0, count).TrimEnd('\0').Equals(Device, StringComparison.OrdinalIgnoreCase), "Device changed");
            var report = Topology.Diagnose();
            Native.Require(!LiteControl.Worker.Running() && report.Instance == instance && report.CanRestart, "Display in use");
            var start = new ProcessStartInfo(Path.Combine(Environment.SystemDirectory, "pnputil.exe"))
                { UseShellExecute = false, CreateNoWindow = true };
            start.ArgumentList.Add("/restart-device");
            start.ArgumentList.Add(instance);
            using var child = Process.Start(start) ?? throw new Win32Exception(2);
            if (!child.WaitForExit(30000)) throw new Win32Exception(1460);
            if (child.ExitCode != 0) throw new Win32Exception(child.ExitCode);
        }
        finally { SetupDiDestroyDeviceInfoList(set); }
    }
    static void Install(ZipArchive zip, Package package)
    {
        if (Instance != null || Installed()) throw new Win32Exception(183);
        Ensure(CreateDirectoryW(Config, 0));
        var created = new List<string>();
        try
        {
            foreach (var name in Files)
            {
                var path = Path.Combine(Config, name);
                using var file = new FileStream(path, FileMode.CreateNew, FileAccess.Write, FileShare.None);
                created.Add(path);
                using var input = Entry(zip, name).Open(); input.CopyTo(file);
            }
            var published = new StringBuilder(1024);
            const int noOverwrite = 8;
            Ensure(SetupCopyOEMInfW(created[0], null, 1, noOverwrite, published, published.Capacity, 0, 0));
            try { InstallDevice(created[0], published.ToString(), package); }
            catch { DeletePackage(published.ToString()); throw; }
        }
        catch
        {
            foreach (var path in created) File.Delete(path);
            if (!Directory.EnumerateFileSystemEntries(Config).Any()) Directory.Delete(Config);
            throw;
        }
    }
    // The signed archives use different casing for the catalog file.
    static ZipArchiveEntry Entry(ZipArchive zip, string name) =>
        zip.Entries.Single(e => e.FullName.Equals(name, StringComparison.OrdinalIgnoreCase));
    static bool Matches(string path, ZipArchiveEntry item)
    {
        using var input = item.Open();
        using var existing = File.OpenRead(path);
        return SHA256.HashData(input).SequenceEqual(SHA256.HashData(existing));
    }
    static void Uninstall(ZipArchive zip)
    {
        string instance = Instance ?? throw new Win32Exception(1168);
        using var key = Registry.LocalMachine.OpenSubKey(Key)!;
        string inf = key.GetValue("Inf") as string ?? "";
        Native.Require(System.Text.RegularExpressions.Regex.IsMatch(inf, @"^oem[0-9]+\.inf$", System.Text.RegularExpressions.RegexOptions.IgnoreCase), "Unknown INF");
        var published = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.Windows), "INF", inf);
        if (File.Exists(published))
        {
            Native.Require(Matches(published, zip.GetEntry("MttVDD.inf")!), "Driver package changed, use Device Manager");
            var cls = DisplayClass;
            var set = SetupDiCreateDeviceInfoList(ref cls, 0); Ensure(set != -1);
            try
            {
                var dev = new DeviceData { Size = Marshal.SizeOf<DeviceData>() };
                if (SetupDiOpenDeviceInfoW(set, instance, 0, 0, ref dev))
                {
                    byte[] hardware = new byte[4096];
                    Ensure(SetupDiGetDeviceRegistryPropertyW(set, ref dev, 1, out _, hardware, hardware.Length, out var count));
                    Native.Require(Encoding.Unicode.GetString(hardware, 0, count).TrimEnd('\0').Equals(Device, StringComparison.OrdinalIgnoreCase), "Device changed");
                    Ensure(SetupDiCallClassInstaller(5, set, ref dev));
                }
                else if (Marshal.GetLastWin32Error() != unchecked((int)0xe000020b)) throw new Win32Exception();
            }
            finally { SetupDiDestroyDeviceInfoList(set); }
            DeletePackage(published);
        }
        else if (Installed()) throw new Win32Exception(183);
        if (Directory.Exists(Config) && !File.GetAttributes(Config).HasFlag(FileAttributes.ReparsePoint))
        {
            foreach (string name in Files)
            {
                string path = Path.Combine(Config, name);
                if (File.Exists(path) && Matches(path, Entry(zip, name))) File.Delete(path);
            }
            if (!Directory.EnumerateFileSystemEntries(Config).Any()) Directory.Delete(Config);
        }
        Registry.LocalMachine.DeleteSubKey(Key);
    }
    static void Repair(ZipArchive old, Package previous)
    {
        Native.Require(Topology.Diagnose().CanRepair, "Display cannot be changed");
        using var replacement = Verified(Win10);
        // Leave user-edited settings and unrelated driver installations alone.
        Native.Require(Directory.Exists(Config) && !File.GetAttributes(Config).HasFlag(FileAttributes.ReparsePoint)
            && Directory.EnumerateFileSystemEntries(Config).All(p =>
                Files.Contains(Path.GetFileName(p), StringComparer.OrdinalIgnoreCase) &&
                !File.GetAttributes(p).HasFlag(FileAttributes.ReparsePoint) && Matches(p, Entry(old, Path.GetFileName(p))))
            && Directory.EnumerateDirectories(Path.Combine(Environment.SystemDirectory,
                "DriverStore", "FileRepository"), "mttvdd.inf_*").Count() == 1, "Driver installation changed");
        Uninstall(old);
        try { Install(replacement, Win10); }
        catch
        {
            if (!Directory.Exists(Config) && !Installed()) Install(old, previous);
            throw;
        }
    }
    internal static int Admin(int parent, string operation)
    {
        try
        {
            using var me = WindowsIdentity.GetCurrent();
            if (!new WindowsPrincipal(me).IsInRole(WindowsBuiltInRole.Administrator)) return 5;
            using var client = Process.GetProcessById(parent);
            if (client.MainModule?.FileName != Environment.ProcessPath) return 5;
            if (LiteControl.Worker.Running()) return 170;
            var package = operation == "install" ? Preferred : Existing() ?? throw new Win32Exception(1168);
            using var zip = Verified(package);
            if (operation == "install") Install(zip, package);
            else if (operation == "restart") Restart(zip);
            else if (operation == "repair") Repair(zip, package);
            else if (operation == "remove") Uninstall(zip);
            else return 87;
            return 0;
        }
        catch (Win32Exception e) { return e.NativeErrorCode; }
        catch (Exception e) { return e.HResult; }
    }
}
