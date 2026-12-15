namespace LiteControl;

internal sealed partial class PreviewWindow
{
    readonly Func<PointerSample>? readPointer;
    readonly System.Windows.Forms.Timer pointerClock = new() { Interval = 60 };
    readonly PointerMotion pointerMotion = new();
    Rectangle pointerBox;
    PointerSample lastPointer;
    bool pointerLive;
    internal bool PointerLive => pointerLive;

    void ClearPointer()
    {
        if (pointerLive) Dirty(pointerMotion.Tip);
        pointerLive = false;
        lastPointer = default;
        pointerMotion.Reset();
    }

    void Dirty(PointF tip)
    {
        int r = Unit(56);
        var dirty = new Rectangle((int)tip.X - r,(int)tip.Y - r,2*r,2*r);
        dirty.Intersect(pointerBox);
        if (!dirty.IsEmpty) Invalidate(dirty);
    }

    void AdvancePointer()
    {
        if (!NeedsFrame) { pointerClock.Stop(); ClearPointer(); return; }
        if (!ready || pointerBox.IsEmpty || readPointer == null) return;
        long now = Environment.TickCount64;
        var sample = readPointer();
        if (!sample.Visible(now) || sample.X < 0 || sample.Y < 0 ||
            sample.X >= resolution.Width || sample.Y >= resolution.Height)
        {
            ClearPointer();
            pointerClock.Interval = 60;
            return;
        }
        var p = new PointF(pointerBox.Left + (float)sample.X * pointerBox.Width / resolution.Width,
            pointerBox.Top + (float)sample.Y * pointerBox.Height / resolution.Height);
        if (pointerLive && sample == lastPointer && !pointerMotion.Moving(now) && pointerMotion.Tip == p)
        {
            pointerClock.Interval = 48;
            return;
        }
        if (pointerLive) Dirty(pointerMotion.Tip);
        pointerMotion.Update(sample,p,now);
        pointerLive = true;
        lastPointer = sample;
        Dirty(pointerMotion.Tip);
        pointerClock.Interval = 16;
    }
}
