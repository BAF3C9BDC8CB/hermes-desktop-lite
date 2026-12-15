using System.Runtime.InteropServices;
using static LiteControl.Problem;
using static ScreenLab.Native;

namespace LiteControl;

internal static partial class Messages
{
    [StructLayout(LayoutKind.Sequential)]
    struct ThreadInfo
    {
        public uint Size, Flags;
        public nint Active, Focus, Capture, MenuOwner, MoveSize, Caret;
        public Rect CaretBounds;
    }
    [DllImport("user32")] static extern bool GetGUIThreadInfo(uint id, ref ThreadInfo info);
    [DllImport("user32")] static extern uint MapVirtualKeyW(uint code, uint map);
    [DllImport("user32", SetLastError = true)]
    static extern nint SendMessageTimeoutW(nint h, uint message, nint wp, nint lp, uint options, uint wait, out nint reply);
    internal static bool IsEdit(nint h)
    {
        var name = Win.Class(h);
        return name.Equals("Edit", StringComparison.OrdinalIgnoreCase) ||
            name.StartsWith("WindowsForms10.EDIT.", StringComparison.OrdinalIgnoreCase) ||
            name.StartsWith("RichEdit", StringComparison.OrdinalIgnoreCase);
    }
    internal static bool TryCaret(nint h, Point absolute, Action begin)
    {
        // A native edit's WM_LBUTTONDOWN may activate its parent. Place the
        // caret with edit messages, without asking Windows for keyboard focus.
        nint Read(uint msg, nint w, nint l)
        {
            Check(SendMessageTimeoutW(h, msg, w, l, 0x23, 300, out var value) != 0,
                "edit_timeout", "The text control did not respond.");
            return value;
        }
        var count = Read(0x000e, 0, 0);
        int index = 0;
        if (count != 0)
        {
            // RichEdit expects a pointer for EM_CHARFROMPOS, not packed x/y.
            if (Win.Class(h).StartsWith("RichEdit", StringComparison.OrdinalIgnoreCase) || count > 65534) return false;
            var hit = Read(0x00d7, 0, Packed(Win.LogicalLocal(h, absolute)));
            if (hit == -1) return false;
            index = (int)(hit & 65535);
            if (index > count) return false;
        }
        begin();
        Read(0x00b1, index, index);
        return true;
    }
    internal static bool IsCapturing(nint child)
    {
        var info = new ThreadInfo { Size = (uint)Marshal.SizeOf<ThreadInfo>() };
        uint thread = GetWindowThreadProcessId(child, out _);
        return thread != 0 && GetGUIThreadInfo(thread, ref info) && info.Capture == child;
    }

    static readonly Dictionary<string, Keys> Navigation = new(StringComparer.OrdinalIgnoreCase)
    {
        ["Enter"] = Keys.Enter, ["Tab"] = Keys.Tab, ["Backspace"] = Keys.Back,
        ["Delete"] = Keys.Delete, ["Escape"] = Keys.Escape, ["Space"] = Keys.Space,
        ["Home"] = Keys.Home, ["End"] = Keys.End, ["PageUp"] = Keys.PageUp, ["PageDown"] = Keys.PageDown,
        ["Left"] = Keys.Left, ["Right"] = Keys.Right, ["Up"] = Keys.Up, ["Down"] = Keys.Down
    };

    static nint KeyRecipient(Target t)
    {
        var info = new ThreadInfo { Size = (uint)Marshal.SizeOf<ThreadInfo>() };
        uint thread = GetWindowThreadProcessId(t.H, out _);
        Check(thread != 0 && GetGUIThreadInfo(thread, ref info), "target_unavailable", "Window thread unavailable.");
        // A UI thread can own several documents or a modal dialog.
        if (info.Focus == 0) return t.H;
        Check(Pid(info.Focus) == t.Id && GetAncestor(info.Focus, 2) == t.H && Win.IsWindowEnabled(info.Focus),
            "focus_elsewhere", "The active control belongs to another window. Capture the intended window.");
        return info.Focus;
    }

    static nint CheckedReceiver(Target t, nint clicked)
    {
        Check(Pid(clicked) == t.Id && GetAncestor(clicked, 2) == t.H && Win.IsWindowEnabled(clicked)
            && IsWindowVisible(clicked), "target_changed", "The selected input control is no longer available.");
        var focused = KeyRecipient(t);
        Check(focused == t.H || focused == clicked || IsEdit(clicked), "focus_elsewhere", "A different control has focus.");
        return clicked;
    }

    internal static Keys ParseKey(string name)
    {
        if (!Navigation.TryGetValue(name, out var key))
        {
            int f = 0;
            Check(name.StartsWith('F') && int.TryParse(name.AsSpan(1), out f) && f is >= 1 and <= 12,
                "invalid_key", "Use a single navigation key or F1 through F12.");
            key = Keys.F1 + (f - 1);
        }
        return key;
    }

    internal static async Task<string> Key(Target t, Request req, Action begin, Action verify, nint clicked = 0)
    {
        var recipient = clicked == 0 ? KeyRecipient(t) : CheckedReceiver(t, clicked);
        string name = req.Need("key");
        if (name.Contains('+'))
        {
            var keys = ForegroundInput.Chord(name);
            Check(IsEdit(recipient) && keys.Length == 2 && keys[0] == Keys.ControlKey, "foreground_required",
                "This combination requires foreground delivery.");
            uint message = keys[1] switch
            {
                Keys.A => 0xb1, Keys.X => 0x300, Keys.C => 0x301, Keys.V => 0x302, Keys.Z => 0x304,
                _ => throw new Problem("foreground_required", "This combination requires foreground delivery.")
            };
            begin();
            Send(recipient, message, 0, message == 0xb1 ? -1 : 0);
            return "unverified";
        }
        var key = ParseKey(name);
        int bits = 1 | ((int)MapVirtualKeyW((uint)key, 0) << 16);
        if (key is >= Keys.PageUp and <= Keys.Down or Keys.Delete) bits |= 1 << 24;
        begin();
        Send(recipient, 0x100, (int)key, bits);
        try { await Task.Delay(35); verify(); }
        finally
        {
            if (t.Live && Pid(recipient) == t.Id && GetAncestor(recipient, 2) == t.H)
                Send(recipient, 0x101, (int)key, bits | unchecked((int)0xc0000000));
        }
        return "unverified";
    }

    internal static async Task<string> Button(Target t, Request req, Action begin, Action verify, Action<Point, PointerPhase> feedback)
    {
        Point screen = Absolute(t, PointOf(req));
        nint child = Recipient(t, screen);
        int local = Packed(Win.Local(child, screen));
        bool right = req.Command == "right_click";
        bool middle = req.Command == "middle_click";
        begin();
        Send(child, 0x200, 0, local);
        for (int i = 0; i < (right || middle ? 1 : 2); i++)
        {
            await Task.Delay(35);
            verify();
            Check(Recipient(t, screen) == child, "target_changed", "Control changed between clicks.");
            Send(child, middle ? 0x207u : right ? 0x204u : i == 0 ? 0x201u : 0x203u, middle ? 16 : right ? 2 : 1, local);
            try { feedback(screen, PointerPhase.Down); await Task.Delay(30); verify(); }
            finally
            {
                if (t.Live && Pid(child) == t.Id && GetAncestor(child, 2) == t.H)
                    Send(child, middle ? 0x208u : right ? 0x205u : 0x202u, 0, local);
            }
            feedback(screen, PointerPhase.Up);
        }
        return "unverified";
    }
}
