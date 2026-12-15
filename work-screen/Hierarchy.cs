using System.Windows.Automation;
using static LiteControl.Problem;

namespace LiteControl;

internal static partial class Controls
{
    // Preserve the control hierarchy even for non-actionable labels. Node IDs
    // are structural. Only a matched field from this inspection accepts input.
    internal static object Hierarchy(Target target, bool labels)
    {
        const int countLimit = 512, depthLimit = 40;
        var root = AutomationElement.FromHandle(target.H);
        var fields = target.Fields.ToDictionary(pair => string.Join(".", pair.Value.Element.GetRuntimeId()), pair => pair.Key);
        var nodes = new List<object>();
        bool truncated = false;
        int visited = 0;
        var walker = TreeWalker.ControlViewWalker;
        var cache = new CacheRequest { TreeScope = TreeScope.Element };
        foreach (var property in new[] { AutomationElement.ProcessIdProperty, AutomationElement.ControlTypeProperty,
            AutomationElement.IsPasswordProperty, AutomationElement.IsEnabledProperty,
            AutomationElement.IsOffscreenProperty, AutomationElement.BoundingRectangleProperty })
            cache.Add(property);
        if (labels) cache.Add(AutomationElement.NameProperty);

        void Children(AutomationElement parent, int parentId, int depth)
        {
            if (depth > depthLimit) { truncated = true; return; }
            for (var e = walker.GetFirstChild(parent, cache); e != null; e = walker.GetNextSibling(e, cache))
            {
                if (++visited > countLimit) { truncated = true; return; }
                var c = e.Cached;
                if (c.ProcessId != target.Id || c.IsPassword) continue;
                var rect = c.BoundingRectangle;
                bool bounded = !rect.IsEmpty && double.IsFinite(rect.X) && double.IsFinite(rect.Y) &&
                    double.IsFinite(rect.Width) && double.IsFinite(rect.Height);
                var client = target.Current.Client;
                int node = nodes.Count + 1;
                string? name = labels ? c.Name : null;
                int field = fields.GetValueOrDefault(string.Join(".", e.GetRuntimeId()));
                nodes.Add(new { node, parent = parentId, role = c.ControlType.ProgrammaticName.Split('.').Last(),
                    enabled = c.IsEnabled, offscreen = c.IsOffscreen, field = field == 0 ? (int?)null : field,
                    label = name?[..Math.Min(200, name.Length)],
                    bounds = bounded ? Win.Box(new Rectangle((int)rect.X - client.Left, (int)rect.Y - client.Top,
                        (int)rect.Width, (int)rect.Height)) : null });
                Children(e, node, depth + 1);
                if (visited >= countLimit && truncated) return;
            }
        }
        Children(root, 0, 1);
        Check(!target.Refresh(), "stale_observation", "Window moved during tree inspection.");
        return new { nodes, truncated };
    }
}
