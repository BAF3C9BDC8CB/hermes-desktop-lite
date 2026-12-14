namespace LiteControl;

// One contact sequence can produce one tap, one physical click, or a continuous
// vertical pan. An incomplete or ambiguous sequence never degrades to a tap.
internal sealed class PadRecognizer(PadSettings settings)
{
    internal enum Kind { Tap = 1, Press, Wheel }
    internal readonly record struct Action(Kind Type, int Delta = 0);
    PrecisionPad.Contact? start, a, b;
    long since, last;
    bool button, blocked, panning, consumed;
    double travel;
    internal bool Tracking => start != null || a != null || blocked || consumed;
    internal void Reset()
    {
        start = a = b = null;
        button = blocked = panning = consumed = false;
        travel = 0;
    }
    internal Action? Feed(PrecisionPad.Frame frame, long now)
    {
        if (Tracking && now - last > 120) { Reset(); blocked = true; }
        last = now;
        if (frame.Count == 0)
        {
            Action? action = null;
            if (frame.Lift && !frame.Pressed && start != null && !blocked && !consumed && a == null)
            {
                long age = now - since;
                if (button && age is >= 12 and <= 1200) action = new(Kind.Press);
                else if (!button && settings.Tap && age is >= 18 and <= 280) action = new(Kind.Tap);
            }
            Reset();
            blocked = frame.Invalid;
            return action;
        }
        if (consumed || blocked) return null;
        if (frame.Count == 2)
        {
            if (button || frame.Pressed || !settings.Pan) { blocked = true; return null; }
            return Pan(frame.First, frame.Second);
        }
        if (frame.Count != 1 || a != null) { blocked = true; return null; }
        var p = frame.First;
        if (start == null) { start = p; since = now; }
        var origin = start.Value;
        if (origin.Id != p.Id || Math.Abs(p.Xmm - origin.Xmm) > 2.4 || Math.Abs(p.Ymm - origin.Ymm) > 2.4)
            blocked = true;
        if (frame.Pressed)
        {
            if (settings.RightZone && p.RightZone) blocked = true;
            button = true;
        }
        else if (button)
        {
            consumed = true;
            if (!blocked && now - since is >= 12 and <= 1200) return new(Kind.Press);
        }
        return null;
    }

    Action? Pan(PrecisionPad.Contact x, PrecisionPad.Contact y)
    {
        if (a is not { } oldA || b is not { } oldB)
        {
            a = x; b = y;
            return null;
        }
        double dy1 = x.Ymm - oldA.Ymm, dy2 = y.Ymm - oldB.Ymm;
        double dx1 = x.Xmm - oldA.Xmm, dx2 = y.Xmm - oldB.Xmm;
        double dy = (dy1 + dy2) * 0.5, dx = (dx1 + dx2) * 0.5;
        if (x.Id != oldA.Id || y.Id != oldB.Id || Math.Abs(dy1-dy2) > 2.5 ||
            Math.Abs(dx1-dx2) > 2.5 || Math.Abs(dy) > 12 || Math.Abs(dx) > 12)
        {
            blocked = true;
            return null;
        }
        if (!panning && (Math.Abs(dy) < 2.3 || dy1 * dy2 <= 0 || Math.Abs(dy) < Math.Abs(dx)*1.15))
            return null;
        panning = true;
        a = x; b = y;
        if (dy1 * dy2 < 0 || Math.Abs(dx) > Math.Abs(dy)) return null;
        if (dy * travel < 0 && Math.Abs(dy) > 0.25) travel = 0;
        travel += dy;
        int steps = (int)(travel / 2.3);
        if (steps == 0) return null;
        travel -= steps * 2.3;
        return new(Kind.Wheel, Math.Clamp(steps, -3, 3) * (settings.Reverse ? -120 : 120));
    }
}
