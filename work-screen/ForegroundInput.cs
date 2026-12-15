using System.Runtime.InteropServices;
using static LiteControl.Problem;
using static ScreenLab.Native;

namespace LiteControl;

// Explicit desktop delivery only. Never activate a window or switch screens
// to make an action possible. The normal background routes do not call this.
internal static class ForegroundInput
{
    [StructLayout(LayoutKind.Explicit, Size = 40)]
    struct Input
    {
        [FieldOffset(0)] internal uint Type;
        [FieldOffset(8)] internal int X;
        [FieldOffset(12)] internal int Y;
        [FieldOffset(16)] internal int Data;
        [FieldOffset(20)] internal uint Flags;
        [FieldOffset(24)] internal uint Time;
        [FieldOffset(8)] internal ushort Key;
        [FieldOffset(10)] internal ushort Scan;
        [FieldOffset(12)] internal uint KeyFlags;
    }

    [DllImport("user32")] static extern uint SendInput(uint count, Input[] input, int size);
    [DllImport("user32")] static extern short GetAsyncKeyState(int key);
    [DllImport("user32")] static extern bool GetPhysicalCursorPos(out Point p);
    [DllImport("user32")] static extern int GetSystemMetrics(int index);
    static bool Held(int key) => GetAsyncKeyState(key) < 0;
    static void FreeHands() =>
        Check(!Held(1) && !Held(2) && !Held(4) && !Held(16) && !Held(17) && !Held(18) && !Held(91) && !Held(92),
            "input_busy", "Release physical buttons and modifiers before a foreground action.");

    static void Send(params Input[] events)
    {
        uint count = SendInput((uint)events.Length, events, Marshal.SizeOf<Input>());
        if (count == events.Length) return;
        // Only release keys that this partially accepted array pressed.
        var held = new List<Input>();
        for (int i = 0; i < count; i++)
        {
            var e = events[i];
            if (e.Type != 1) continue;
            if ((e.KeyFlags & 2) == 0) { e.KeyFlags |= 2; held.Insert(0, e); }
            else if (held.Count > 0) held.RemoveAt(0);
        }
        if (held.Count > 0) SendInput((uint)held.Count, held.ToArray(), Marshal.SizeOf<Input>());
        throw new Problem("input_rejected", "Windows did not accept the entire input. Check the result before continuing.");
    }

    internal static Keys[] Chord(string name)
    {
        var parts = name.Split('+', StringSplitOptions.TrimEntries);
        var keys = new List<Keys>();
        foreach (var part in parts[..^1])
        {
            var modifier = part.ToLowerInvariant() switch
            {
                "ctrl" or "control" => Keys.ControlKey,
                "alt" => Keys.Menu,
                "shift" => Keys.ShiftKey,
                _ => throw new Problem("invalid_key", "Use Ctrl, Alt or Shift followed by one key.")
            };
            Check(!keys.Contains(modifier), "invalid_key", "Duplicate modifier.");
            keys.Add(modifier);
        }
        string key = parts[^1].ToUpperInvariant();
        keys.Add(key.Length == 1 && char.IsAsciiLetterOrDigit(key[0]) ? (Keys)key[0] : Messages.ParseKey(key));
        return [..keys];
    }

    static Input Key(Keys k, bool up) => new()
    {
        Type = 1, Key = (ushort)k, KeyFlags = (up ? 2u : 0u) |
            (k is >= Keys.PageUp and <= Keys.Down or Keys.Delete ? 1u : 0u)
    };

    static Input Move(Point p)
    {
        var r = SystemInformation.VirtualScreen;
        Check(r.Contains(p), "outside_display", "Point outside the desktop.");
        return new Input { X = (int)((p.X - r.X + .5) * 65536 / r.Width),
            Y = (int)((p.Y - r.Y + .5) * 65536 / r.Height), Flags = 0xc001 };
    }

    internal static async Task Run(Target target, Request q, Action begin, Action verify, List<Point>? path,
        PointerReturn? visit, Action<Point, PointerPhase> feedback)
    {
        void CheckFocus()
        {
            verify();
            Check(GetForegroundWindow() == target.H, "not_foreground", "Only the already focused window accepts foreground input.");
        }
        Check(q.GatewayForeground || Bridge.Label == null && !target.Moved, "foreground_unavailable",
            "Use an in-place window for explicit foreground input. In Hermes use the gateway foreground route.");
        CheckFocus();
        FreeHands();
        if (q.Command == "key")
        {
            var keys = Chord(q.Need("key"));
            Check(!Held((int)keys[^1]), "input_busy", "Key already held.");
            begin(); CheckFocus();
            Send([..keys.Select(k => Key(k, false)), ..keys.Reverse().Select(k => Key(k, true))]);
            return;
        }
        if (q.Command == "type")
        {
            string text = q.Need("text");
            Check(text.Length is > 0 and <= 1024 && !text.Any(char.IsControl) && !q.Has("field"),
                "invalid_text", "Use one text line and the currently focused editor.");
            begin();
            foreach (var chunk in text.Chunk(24))
            {
                CheckFocus(); FreeHands();
                Send(chunk.SelectMany(c => new[] { new Input { Type = 1, Scan = c, KeyFlags = 4 },
                    new Input { Type = 1, Scan = c, KeyFlags = 6 } }).ToArray());
                await Task.Delay(10);
            }
            return;
        }
        var local = path ?? (q.Command == "drag" ? Stroke.Parse(q.Need("path")) : [Messages.PointOf(q)]);
        var points = local.Select(p => Messages.Absolute(target, p)).ToArray();
        var receiver = Messages.Recipient(target, points[0]);
        foreach (var p in points) Check(Messages.Recipient(target, p) == receiver, "target_changed", "Pointer path crosses controls.");
        int steps = q.Command == "scroll" ? q.Number("steps", -50, 50) : 1;
        Check(steps != 0, "invalid_steps", "Wheel count must be nonzero.");
        void ValidatePoint(Point p)
        {
            CheckFocus();
            Check(GetPhysicalCursorPos(out var actual) && actual == p && Messages.Recipient(target, p) == receiver,
                "target_changed", "The pointer moved or the target is covered.");
        }
        void Mouse(Input input, Point position, bool releasing = false)
        {
            visit!.BeforeMove(releasing);
            input.Time = unchecked((uint)Environment.TickCount);
            Send(input);
            visit.Sent(position, input.Time);
        }
        begin(); CheckFocus();
        Mouse(Move(points[0]), points[0]);
        feedback(points[0], PointerPhase.Move);
        await Task.Delay(35);
        ValidatePoint(points[0]); FreeHands();
        if (q.Command == "hover") return;
        if (q.Command == "scroll")
        {
            Mouse(new Input { Flags = q.Has("horizontal") ? 0x1000u : 0x800u, Data = steps * 120 }, points[0]);
            feedback(points[0], PointerPhase.Scroll);
            return;
        }
        bool middle = q.Command == "middle_click";
        bool secondary = (q.Command == "right_click") ^ (GetSystemMetrics(23) != 0);
        for (int i = 0; i < (q.Command == "double_click" ? 2 : 1); i++)
        {
            ValidatePoint(points[0]); FreeHands();
            var last = points[0];
            Mouse(new Input { Flags = middle ? 32u : secondary ? 8u : 2u }, last);
            try
            {
                feedback(last, q.Command == "drag" ? PointerPhase.Drag : PointerPhase.Down);
                for (int j = 1; j < points.Length; j++)
                {
                    ValidatePoint(points[j - 1]);
                    Check(Messages.Recipient(target, points[j]) == receiver, "target_changed", "Pointer path is covered.");
                    Mouse(Move(points[j]), points[j]);
                    last = points[j];
                    feedback(last, PointerPhase.Drag);
                    await Task.Delay(8);
                }
            }
            finally
            {
                Mouse(new Input { Flags = middle ? 64u : secondary ? 16u : 4u }, last, releasing: true);
                feedback(last, PointerPhase.Up);
            }
            if (q.Command == "double_click" && i == 0) await Task.Delay(50);
        }
    }
}
