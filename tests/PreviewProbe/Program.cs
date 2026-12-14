using System.Runtime.InteropServices;
using LiteControl;

internal static class Program
{
    [DllImport("user32")] static extern int GetWindowLongW(nint hwnd, int index);
    [DllImport("user32")] static extern nint GetWindow(nint hwnd, uint kind);
    [DllImport("user32")] static extern bool IsIconic(nint hwnd);
    [DllImport("user32")] static extern nint SendMessageW(nint hwnd, uint msg, nint w, nint l);

    static void Verify(bool valid, string name)
    {
        if (!valid) throw new InvalidOperationException(name);
        Console.WriteLine("PASS " + name);
    }

    [DllImport("user32", CharSet=CharSet.Unicode)] static extern nint FindWindowW(string cls, string? name);
    [DllImport("user32")] static extern bool IsWindowVisible(nint hwnd);
    [DllImport("user32")] static extern uint GetDpiForWindow(nint hwnd);
    static int Z(nint target)
    {
        int rank = 0;
        ScreenLab.Native.EnumWindows((h, _) => {
            if (h == target) return false;
            if (IsWindowVisible(h)) rank++;
            return true;
        }, 0);
        return rank;
    }

    [STAThread]
    static void Main(string[] args)
    {
        Application.SetHighDpiMode(HighDpiMode.PerMonitorV2);
        Application.EnableVisualStyles();
        if (args is ["--live"])
        {
            var handles = new List<nint>();
            var pids = System.Diagnostics.Process.GetProcessesByName("LiteCUA").Select(p=>p.Id).ToHashSet();
            var tray = FindWindowW("Shell_TrayWnd", null);
            ScreenLab.Native.EnumWindows((h,_) => {
                if (h==tray || IsWindowVisible(h) && pids.Contains(ScreenLab.Native.Pid(h))) handles.Add(h);
                return true;
            },0);
            foreach(var h in handles)
                Console.WriteLine($"{(h==tray ? "tray" : "app")} z={Z(h)} {ScreenLab.Native.Bounds(h)} ex={GetWindowLongW(h,-20):X}");
            return;
        }
        foreach (var area in new[] { new Rectangle(-1920, 0, 1920, 1080), new Rectangle(0, 0, 2880, 1800) })
        {
            int d = area.Width == 1920 ? 34 : 60;
            var strips = EdgeGlow.Strips(area,d).ToArray();
            Verify(strips.Length == 4 && strips.All(area.Contains) &&
                !strips.Any(a => strips.Any(b => b != a && a.IntersectsWith(b))), "separate edge strips");
            int Alpha(int x,int y) => (int)((uint)EdgeGlow.Pixel(x,y,area.Width,area.Height,d)>>24);
            int x = area.Width / 2, y = area.Height / 2;
            Verify(Alpha(0,0)==204 && Alpha(x,0)==204 && Alpha(x,d/2) is >=24 and <=32 &&
                Alpha(x,d-1)==0 && Alpha(x,y)==0 && Alpha(0,y)==204 &&
                Alpha(area.Width-1,y)==204 && Alpha(x,area.Height-1)==204, "cubic falloff, all four edges, clear middle");
        }

        if (args is ["--geometry-only"]) return;
        using var window = new PreviewWindow(_ => { });
        void Refresh() => window.ShowWork(new Size(1920,1080), ["Paint"], false);
        void Click(string id)
        {
            var b = window.Buttons().Single(b=>b.Id==id).Box;
            int loc = (b.X+b.Width/2) | (b.Y+b.Height/2)<<16;
            SendMessageW(window.Handle, 0x201,1,loc);
            SendMessageW(window.Handle, 0x202,0,loc);
        }
        Refresh();
        var screen=Screen.PrimaryScreen!;
        var taskbar = FindWindowW("Shell_TrayWnd", null);
        var depth = (int)Math.Round(34 * GetDpiForWindow(window.Handle) / 96.0);
        Console.WriteLine($"Desktop {screen.Bounds} area {screen.WorkingArea} bar {ScreenLab.Native.Bounds(taskbar)}");
        var edges = EdgeGlow.Strips(screen.Bounds,depth).Select(r=>new EdgeGlow(screen.Bounds,r,depth)).ToArray();
        void Report(string phase)
        {
            Application.DoEvents();
            Console.WriteLine($"{phase} taskbar={Z(taskbar)}");
            var expected = EdgeGlow.Strips(screen.Bounds, depth);
            Verify(edges.All(edge => IsWindowVisible(edge.Handle)) &&
                expected.SequenceEqual(edges.Select(edge => ScreenLab.Native.Bounds(edge.Handle))),
                $"physical pixel coverage on all edges ({phase})");
        }
        Report("created");
        var normal = window.Bounds;
        var styles = GetWindowLongW(window.Handle,-20);
        Verify(window.ShowInTaskbar && GetWindow(window.Handle,4)==0 && (styles & 0x40080)==0x40000, "unowned taskbar app window, not a tool window");
        Click("zoom");
        var large = window.Bounds;
        Verify(large.Width>normal.Width,"enlarged");
        Click("minimize");
        Refresh();
        Thread.Sleep(350);
        Report("minimized");
        Verify(IsIconic(window.Handle) && !window.NeedsFrame,"minimized, video suspended through status refresh");
        SendMessageW(window.Handle,0x112,0xf120,0);
        Refresh();
        Verify(!IsIconic(window.Handle) && window.NeedsFrame && window.Bounds==large,"system restore recovers expanded bounds");
        Click("zoom");
        Verify(window.Bounds==normal,"normal size retained");
        Click("minimize");
        Refresh();
        Verify(IsIconic(window.Handle),"minimize from small size");
        SendMessageW(window.Handle,0x112,0xf120,0);
        Refresh();
        Verify(window.Bounds==normal && window.NeedsFrame,"restore small window");
        Thread.Sleep(350);
        Report("restored");
        foreach (var e in edges) e.Dispose();
    }
}
