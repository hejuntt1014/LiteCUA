using System;
using System.Diagnostics;
using System.Threading;
using System.Windows.Forms;
using System.Runtime.InteropServices;
using System.Drawing;
using System.IO;
public class PadProbe : Form
{
    [StructLayout(LayoutKind.Sequential)] struct Creation { public uint type, count, feedback; public IntPtr monitor; public uint width, height, options; }
    [StructLayout(LayoutKind.Explicit, Size = 152)]
    struct Packet
    {
        [FieldOffset(0)] public uint type;
        [FieldOffset(12)] public uint id;
        [FieldOffset(20)] public uint flags;
        [FieldOffset(48)] public int x;
        [FieldOffset(52)] public int y;
        [FieldOffset(72)] public uint time;
    }
    [DllImport("user32", SetLastError = true)] static extern IntPtr CreateSyntheticPointerDevice2(ref Creation c);
    [DllImport("user32", SetLastError = true)] static extern bool InjectSyntheticPointerInput(IntPtr device, ref Packet p, uint n);
    [DllImport("user32")] static extern void DestroySyntheticPointerDevice(IntPtr device);
    [DllImport("user32")] static extern bool GetPhysicalCursorPos(out Point pt);
    [DllImport("user32")] static extern bool SetPhysicalCursorPos(int x, int y);
    [DllImport("user32")] static extern short GetAsyncKeyState(int key);
    [DllImport("user32")] static extern IntPtr GetForegroundWindow();

    [DllImport("user32")] static extern IntPtr WindowFromPoint(Point p);
    [DllImport("user32")] static extern IntPtr GetAncestor(IntPtr h, uint kind);
    [DllImport("user32")] static extern uint GetWindowThreadProcessId(IntPtr h,out uint p);
    [DllImport("user32")] static extern IntPtr GetMessageExtraInfo();
    [DllImport("user32")] static extern void mouse_event(uint op, int x, int y, int data, nuint tag);
    [DllImport("user32", CharSet = CharSet.Unicode)] static extern bool SetProp(IntPtr h, string name, IntPtr value);
    int down, up, dbl, nc, enter, leave, tagged, held, moved; IntPtr form;
    protected override void WndProc(ref Message m)
    {
        switch (m.Msg)
        {
            case 0x201: down++; break;
            case 0x203: dbl++; break;
            case 0x202: up++; break;
            case 0xa1: nc++; break;
            case 0x231: enter++; break;
            case 0x232: leave++; break;
            case 0x200: if (((long)m.WParam & 1) != 0) held++; break;
            case 0x216: moved++; break;
        }
        if ((m.Msg == 0x201 || m.Msg == 0x203 || m.Msg == 0x202 || m.Msg == 0xa1) && GetMessageExtraInfo() == (IntPtr)0x4c545041) tagged++;
        base.WndProc(ref m);
    }
    [STAThread]
    public static void Main(string[] a)
    {
        if (a.Length != 2 || a[1] is not ("native" or "suppressed" or "cancel" or "partial" or "press")) { Environment.ExitCode = 2; return; }
        Application.SetHighDpiMode(HighDpiMode.PerMonitorV2);
        using var lab = new PadProbe();
        lab.Text = "LiteCUA · 拖动与双击对照    Esc 结束"; lab.StartPosition = FormStartPosition.Manual;
        var b = Screen.PrimaryScreen.WorkingArea; lab.Bounds = new Rectangle(b.Width / 10, b.Height / 3, b.Width / 2, b.Height / 3);
        lab.TopMost = true; lab.MaximizeBox = false; lab.BackColor = Color.AliceBlue; lab.Show(); lab.Activate(); Application.DoEvents();
        lab.form = lab.Handle; if (!SetProp(lab.Handle, "LiteCUA.PadProbe", (IntPtr)1)) throw new Exception();
        new Thread(() =>
        {
            try { lab.Run(a[0], a[1]); }
            catch (Exception e) { Environment.ExitCode = 1; File.AppendAllText(a[0], e.Message); }
            finally { lab.BeginInvoke(lab.Close); }
        })
        { IsBackground = true }.Start();
        Application.Run(lab);
    }
    void Run(string log, string mode)
    {
        using var report = new StreamWriter(log, false); report.AutoFlush = true;
        var creation = new Creation { type = 5, count = 2, feedback = 3, width = 12000, height = 7500, options = 1 };
        if (mode != "native") creation.options = 3;
        var dev = CreateSyntheticPointerDevice2(ref creation);
        if (dev == IntPtr.Zero) throw new Exception("Create failed");
        var s = Stopwatch.StartNew();
        int pressed = 0;
        bool warming = true; var initial = GetForegroundWindow();
        void guard()
        {
            if ((GetForegroundWindow() != form && (!warming || GetForegroundWindow() != initial)) || GetAsyncKeyState(27) < 0 || !GetPhysicalCursorPos(out var p) || WindowFromPoint(p) != form) throw new Exception("focus, position or Esc");
        }
        void sample(int x = 6100, bool contact = true, bool button = false)
        {
            guard(); var p = new Packet { type = 5, flags = (uint)(0x4000 + (contact ? 6 : 0) + (button ? 16 : 0)), x = x, y = 3200, time = (uint)s.ElapsedMilliseconds + 1 };
            if (!InjectSyntheticPointerInput(dev, ref p, 1)) throw new Exception("inject " + Marshal.GetLastWin32Error());
            Thread.Sleep(10); if (GetAsyncKeyState(1) < 0) pressed++;
        }
        void tap() { for (int i = 0; i < 4; i++) sample(); sample(contact: false); Thread.Sleep(80); }
        void measure(string name, bool title, Action act)
        {
            var b = (Rectangle)Invoke(() => Bounds);
            if (GetForegroundWindow() != form || GetAsyncKeyState(27) < 0 || GetAsyncKeyState(1) < 0) throw new Exception($"not ready fg={GetForegroundWindow() == form} left={GetAsyncKeyState(1)} esc={GetAsyncKeyState(27)}");
            Point center = new(b.X + b.Width / 3, title ? b.Y + (int)Invoke(() => PointToScreen(Point.Empty).Y - Top) / 2 : b.Y + b.Height / 2);
            if (WindowFromPoint(center) != form) throw new Exception("obscured");
            SetPhysicalCursorPos(center.X, center.Y); Thread.Sleep(120);
            down = up = dbl = nc = enter = leave = tagged = held = moved = pressed = 0;
            act(); Thread.Sleep(400);
            GetPhysicalCursorPos(out var p);
            report.WriteLine($"{name} down={down} dbl={dbl} up={up} titlePress={nc} moveLoop={enter}/{leave} moving={moved} held={held} pressed={pressed} ours={tagged} cursorDx={p.X - center.X} windowDx={(int)Invoke(() => Left) - b.X} released={GetAsyncKeyState(1) >= 0}");
        }
        void drag(bool press)
        {
            if (!press) tap();
            for (int i = 0; i < 5; i++) sample();
            // In partial mode Windows already owns the button. Only movement
            // is missing; the engine must not emit another button transition.
            bool partial = mode == "partial";
            guard();
            if (partial) mouse_event(2, 0, 0, 0, 0);
            try
            {
                for (int i = 0; i < 44; i++) sample(6100 + Math.Clamp(i - 4, 0, 35) * 21, true, press);
                sample(6835); sample(6835, false);
            }
            finally { if (partial) mouse_event(4, 0, 0, 0, 0); }
        }
        try
        {
            Thread.Sleep(310);
            if (GetForegroundWindow() != form)
            {
                var pt = (Point)Invoke(() => PointToScreen(new Point(ClientSize.Width / 2, ClientSize.Height / 2)));
                for (int i = 0; i < 35 && WindowFromPoint(pt) != form; i++)
                {
                    if (GetAsyncKeyState(27) < 0) throw new Exception("Esc");
                    Thread.Sleep(30);
                }
                if (WindowFromPoint(pt) != form) {
                    var cover=WindowFromPoint(pt);
                    GetWindowThreadProcessId(cover,out uint pid);
                    throw new Exception($"window covered; sameRoot={form==GetAncestor(cover,2)}, foreground={GetForegroundWindow()==cover}, pid={pid}, inside={Invoke(()=>Bounds.Contains(pt))}");
                }
                if (GetAsyncKeyState(1) < 0 || GetAsyncKeyState(27) < 0) throw new Exception("input busy");
                SetPhysicalCursorPos(pt.X, pt.Y); Thread.Sleep(120);
                guard();
                try { mouse_event(2, 0, 0, 0, 0x4c545041); } finally { mouse_event(4, 0, 0, 0, 0x4c545041); }
                Thread.Sleep(150);
                report.WriteLine("warm foreground=" + (GetForegroundWindow() == form) + " released=" + (GetAsyncKeyState(1) >= 0));
            }
            warming = false;

            File.WriteAllText(log + ".ready", "ready");
            var start = s.ElapsedMilliseconds;
            while (!File.Exists(log + ".start"))
            {
                if (s.ElapsedMilliseconds - start > 6000 || GetAsyncKeyState(27) < 0) throw new Exception("controller unavailable");
                Thread.Sleep(20);
            }
            Thread.Sleep(1650);
            if (mode == "cancel")
            {
                measure("cancel-drag", true, () =>
                {
                    for (int i = 0; i < 5; i++) sample();
                    for (int i = 0; i < 70; i++)
                    {
                        sample(6100 + i * 10, true, true);
                        if (i == 20 && GetAsyncKeyState(1) < 0) File.WriteAllText(log + ".held", "held");
                    }
                    sample(6790); sample(6790, false);
                });
                return;
            }
            if (mode is "partial" or "press")
            {
                measure("press-drag", false, () => drag(true));
                measure("title-press-drag", true, () => drag(true));
                return;
            }
            measure("tap2", false, () => { tap(); tap(); });
            measure("tap-drag", false, () => drag(false));
            measure("press-drag", false, () => drag(true));
            measure("title-tap-drag", true, () => drag(false));
            measure("title-press-drag", true, () => drag(true));
        }
        finally
        {
            Thread.Sleep(240);
            if (GetForegroundWindow() == form && GetAsyncKeyState(1) < 0 && (enter > leave || down + dbl > up))
            {
                report.WriteLine("unexpected held button"); Environment.ExitCode = 1;
                mouse_event(4, 0, 0, 0, 0x4c545041);
            }
            DestroySyntheticPointerDevice(dev); Thread.Sleep(120); report.WriteLine("final release=" + (GetAsyncKeyState(1) >= 0));
        }
    }
}
