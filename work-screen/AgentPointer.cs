using static ScreenLab.Native;
using static LiteControl.Problem;

namespace LiteControl;

// Input only publishes its current contact. Animation never queues an input
// or holds up the next step, even when the UI thread cannot render every frame.
internal sealed class AgentPointer : IDisposable
{
    readonly System.Windows.Forms.Timer clock = new() { Interval = 16 };
    readonly PointerMotion motion = new();
    PenCursor.Marker? marker;
    PointerChannel? channel = null;
    Target? target;
    Layout? layout;
    PointerSample sample, painted;
    long gesture;
    bool onWork, showArrow;
    internal PointerSample WorkSample => onWork ? sample : default;
    internal AgentPointer() => clock.Tick += (_, _) => Render();

    internal void BindPreview(string session)
    {
#if !LITECUA
        if (channel != null) return;
        try { channel = new PointerChannel(session); channel.Write(default); }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException)
        { channel?.Dispose(); channel = null; }
#endif
    }

    internal void Update(Target? t, Point absolute, PointerPhase phase, Rectangle? workArea, bool arrow = true, bool explicitMove = false)
    {
        bool work = workArea?.Contains(absolute) == true;
        if (target != t || layout != t?.Current || onWork != work || showArrow != arrow) Hide();
        target = t;
        layout = t?.Current;
        onWork = work;
        showArrow = arrow;
        var point = work ? Point.Subtract(absolute, (Size)workArea!.Value.Location) : absolute;
        long now = Environment.TickCount64;
        bool dragging = phase == PointerPhase.Drag || phase == PointerPhase.Up && sample.Dragging;
        if (phase == PointerPhase.Drag && !sample.Held) gesture++;
        long pulse = phase is PointerPhase.Down or PointerPhase.Up or PointerPhase.Scroll ? now : 0;
        sample = new(now, gesture, pulse, point.X, point.Y, phase, dragging);
        if (work)
        {
            channel?.Write(sample);
            // Keep preview graphics out of the pixels consumed by the agent.
            if (!explicitMove) { marker?.Hide(); clock.Stop(); return; }
        }
        if (explicitMove && work)
        {
            // The local cursor command still places a visible marker on the target display.
            motion.Reset();
        }
        if (explicitMove || !clock.Enabled)
        {
            Render(explicitMove);
            if (explicitMove) Check(marker != null && IsWindowVisible(marker.Handle),
                "pointer_unavailable", "Cannot display the agent pointer.");
        }
        if (!clock.Enabled && sample.Phase != PointerPhase.Hidden) clock.Start();
        if (clock.Interval > 16) clock.Interval = 16;
    }

    internal void Release()
    {
        if (!sample.Held) return;
        long now = Environment.TickCount64;
        sample = sample with { Phase = PointerPhase.Up, Updated = now, Pulse = now };
        if (onWork) channel?.Write(sample);
        if (clock.Enabled) clock.Interval = 16;
    }

    void Render(bool required = false)
    {
        long now = Environment.TickCount64;
        if (!sample.Visible(now)) { Hide(); return; }
        if (!required && painted == sample && !motion.Moving(now) && clock.Interval > 16) return;
        Point p = new(sample.X, sample.Y);
        if (onWork && layout != null) p.Offset(layout.ScreenBounds.Location);
        motion.Update(sample, p, now);
        try
        {
            marker ??= new PenCursor.Marker(p);
            var dpi = layout?.Dpi ?? 96;
            if (!marker.Render(motion, Math.Max(1, dpi / 96f), now, showArrow))
            {
                Hide();
                if (required) throw new Problem("pointer_unavailable", "Cannot paint the agent pointer.");
                return;
            }
            clock.Interval = motion.Moving(now) ? 16 : 90;
            painted = sample;
        }
        catch (Exception e) when (!required && e is System.ComponentModel.Win32Exception or ArgumentException or System.Runtime.InteropServices.ExternalException)
        { Hide(); }
    }

    internal void CheckLayout()
    {
        if (sample.Phase == PointerPhase.Hidden) return;
        if (!sample.Visible(Environment.TickCount64)) { Hide(); return; }
        if (target == null || layout == null) return;
        try
        {
            Point p = new(sample.X,sample.Y);
            if (onWork) p.Offset(layout.ScreenBounds.Location);
            if (!target.Live || !IsWindowVisible(target.H) || IsIconic(target.H) ||
                Win.Client(target.H) != layout.Client || GetAncestor(WindowFromPoint(p),2) != target.H)
                Hide();
        }
        catch (Problem) { Hide(); }
    }
    internal void Hide()
    {
        clock.Stop();
        marker?.Hide();
        motion.Reset();
        sample = default;
        painted = default;
        if (onWork) channel?.Write(default);
        target = null;
        layout = null;
        onWork = false;
    }
    public void Dispose()
    {
        Hide();
        clock.Dispose();
        channel?.Dispose();
        marker?.DestroyHandle();
    }
}
