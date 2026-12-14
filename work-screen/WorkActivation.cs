using static ScreenLab.Native;

namespace LiteControl;

// Keep the original extended styles intact, including an existing NOACTIVATE bit.
internal sealed class WorkActivation : IDisposable
{
    readonly Stack<Target> changed = new();
    internal void Hold(Target t)
    {
        if (t.Live && SetNoActivate(t.H, true)) changed.Push(t);
    }
    public void Dispose()
    {
        Exception? problem = null;
        while (changed.TryPop(out var t))
        {
            if (!t.Live) continue;
            try { SetNoActivate(t.H, false); }
            catch (System.ComponentModel.Win32Exception e) { if (t.Live) problem ??= e; }
        }
        if (problem != null) throw problem;
    }
}
