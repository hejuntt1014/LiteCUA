using System.Drawing.Drawing2D;
using System.Runtime.InteropServices;
using System.Text.Json;
using ScreenLab;
using Timer = System.Windows.Forms.Timer;

namespace LiteControl;

// Lives in the worker's STA. The preview and stop key survive the short-lived
// CLI process that opened the work screen. Nothing here owns the input focus.
internal sealed class WorkHud : IDisposable
{
    readonly Engine engine;
    readonly string session;
    readonly Banner banner;
    readonly Timer pulse = new() { Interval = 250 };
    readonly Timer video = new() { Interval = 100 };
    readonly List<EdgeGlow> edges = [];
    PreviewWindow? viewer;
    Rectangle primary;
    int depth;
    bool hidden, busy, disposed;
    int steady;

    internal WorkHud(Engine engine, string session)
    {
        this.engine = engine;
        this.session = session;
        banner = new Banner(Command);
        pulse.Tick += (_, _) => Sync();
        video.Tick += (_, _) => Draw();
        Sync();
        pulse.Start();
    }

    void Sync()
    {
        if (disposed || Screen.PrimaryScreen is not { } screen) return;
        int nextDepth = Math.Clamp((int)Math.Round(34 * banner.DeviceDpi / 96.0), 1, Math.Min(screen.Bounds.Width, screen.Bounds.Height) / 2);
        if (screen.Bounds != primary || depth != nextDepth)
        {
            primary = screen.Bounds;
            foreach (var edge in edges) edge.Dispose();
            edges.Clear();
            depth = nextDepth;
            foreach (var strip in EdgeGlow.Strips(primary, depth))
                edges.Add(new EdgeGlow(primary, strip, depth));
            banner.Place(primary);
        }
        var source = engine.WorkDisplay;
        bool show = source != null && !hidden;
        banner.Sync(engine.Paused, source != null, show && viewer?.WindowState != FormWindowState.Minimized);
        if (show)
        {
            viewer ??= new PreviewWindow(Command);
            viewer.ShowWork(source!.Bounds.Size, engine.Applications, engine.Paused);
        }
        else if (viewer?.Visible == true) viewer.Conceal();
        video.Enabled = show && !engine.Paused && viewer?.WindowState != FormWindowState.Minimized;
    }

    void Draw()
    {
        if (engine.WorkDisplay is not { } source || viewer?.NeedsFrame != true) return;
        var area = source.Bounds;
        bool Valid() => Screen.AllScreens.Any(s => !s.Primary && s.DeviceName == source.DeviceName && s.Bounds == area)
            && Screen.AllScreens.All(s => s.DeviceName == source.DeviceName || !area.IntersectsWith(s.Bounds));
        if (!Valid() || (long)area.Width * area.Height > 16000000) { viewer.NoFrame(); return; }
        try
        {
            var pointer = engine.WorkHotspot;
            viewer.ReadFrame(area, pointer);
            if (!Valid()) { viewer.NoFrame(); return; }
            steady = viewer.PublishFrame() ? 0 : Math.Min(12, steady + 1);
            video.Interval = pointer != null ? 55 : steady switch { >= 12 => 500, >= 6 => 250, _ => 100 };
        }
        catch (Exception e) when (e is System.ComponentModel.Win32Exception or ArgumentException or ExternalException)
        {
            viewer.NoFrame();
        }
    }

    async void Command(string action)
    {
        if (disposed) return;
        if (action == "stop") { engine.RequestStop(); return; }
        if (action is "hide" or "toggle")
        {
            if (action == "toggle" && viewer?.WindowState == FormWindowState.Minimized)
            {
                hidden = false;
                viewer.WindowState = FormWindowState.Normal;
            }
            else hidden = action == "hide" || !hidden;
            steady = 0;
            video.Interval = 100;
            Sync();
            return;
        }
        if (busy || action is not ("takeback" or "pause" or "resume")) return;
        busy = true;
        try
        {
            var reply = await Program.Client(new Request(action, new() { ["session"] = session }));
            using var doc = JsonDocument.Parse(reply);
            if (!doc.RootElement.GetProperty("ok").GetBoolean()) System.Media.SystemSounds.Exclamation.Play();
        }
        catch (Exception e) when (e is IOException or TimeoutException or Problem or JsonException)
        {
            if (!disposed) System.Media.SystemSounds.Exclamation.Play();
        }
        finally { busy = false; Sync(); }
    }

    public void Dispose()
    {
        disposed = true;
        pulse.Dispose(); video.Dispose();
        foreach (var edge in edges) edge.Dispose();
        viewer?.Dispose();
        banner.Dispose();
    }

    class Surface : Form
    {
        [DllImport("user32", CharSet = CharSet.Unicode)] static extern bool SetPropW(nint hwnd, string name, nint value);
        internal Surface()
        {
            AutoScaleMode = AutoScaleMode.None;
            StartPosition = FormStartPosition.Manual;
            FormBorderStyle = FormBorderStyle.None;
            ShowInTaskbar = false;
            TopMost = true;
        }
        protected override CreateParams CreateParams
        {
            get
            {
                var p = base.CreateParams;
                p.ExStyle |= 0x08000080;
                return p;
            }
        }
        protected override bool ShowWithoutActivation => true;
        protected override void OnHandleCreated(EventArgs e)
        {
            base.OnHandleCreated(e);
            SetPropW(Handle, "HermesLite.WorkPreview", 1);
        }
        protected override void WndProc(ref Message m)
        {
            if (m.Msg is 0x21 or 0x24b) { m.Result = 3; return; }
            base.WndProc(ref m);
        }
    }

    sealed class Banner : Surface
    {
        [DllImport("user32")] static extern bool RegisterHotKey(nint h, int id, uint modifiers, uint key);
        [DllImport("user32")] static extern bool UnregisterHotKey(nint h, int id);
        [DllImport("dwmapi")] static extern int DwmSetWindowAttribute(nint h, int attribute, ref int option, int size);
        readonly Action<string> command;
        bool registered, paused, virtualScreen, visiblePreview;
        bool en => Bundle.English;
        int U(int n) => (int)Math.Round(n * DeviceDpi / 96.0);
        public Banner(Action<string> action)
        {
            command = action;
            BackColor = Color.FromArgb(22, 37, 50);
            Cursor = Cursors.Hand;
            DoubleBuffered = true;
        }
        protected override void OnHandleCreated(EventArgs e)
        {
            base.OnHandleCreated(e);
            int corners = 2;
            DwmSetWindowAttribute(Handle, 33, ref corners, 4);
            registered = RegisterHotKey(Handle, 1, 0x4000, 0x1B);
        }
        protected override void OnHandleDestroyed(EventArgs e)
        {
            if (registered) UnregisterHotKey(Handle, 1);
            base.OnHandleDestroyed(e);
        }
        internal void Place(Rectangle screen)
        {
            Location = screen.Location;
            _ = Handle;
            int width = Math.Min(screen.Width, U(en ? 352 : 330));
            Bounds = new(screen.Left + (screen.Width - width) / 2, screen.Top + U(52), width, U(32));
            if (!Visible) Show();
        }
        internal void Sync(bool hold, bool available, bool open)
        {
            if ((paused, virtualScreen, visiblePreview) == (hold, available, open)) return;
            (paused, virtualScreen, visiblePreview) = (hold, available, open);
            Invalidate();
        }
        protected override void WndProc(ref Message m)
        {
            if (m.Msg is 0x312 or 0x10) { command("stop"); return; }
            base.WndProc(ref m);
        }
        protected override void OnMouseUp(MouseEventArgs e)
        {
            if (e.Button != MouseButtons.Left || !ClientRectangle.Contains(e.Location)) return;
            command(e.X > Width - U(85) ? "stop" :
                virtualScreen && e.X > Width - U(150) ? "toggle" : paused ? "resume" : "pause");
        }
        protected override void OnPaint(PaintEventArgs e)
        {
            var g = e.Graphics;
            g.SmoothingMode = SmoothingMode.AntiAlias;
            using var font = new Font(en ? "Segoe UI" : "Microsoft YaHei UI", U(12), FontStyle.Regular, GraphicsUnit.Pixel);
            void DrawLabel(string text, int x, int width, Color color) =>
                TextRenderer.DrawText(g, text, font, new Rectangle(x, 0, width, Height), color,
                    TextFormatFlags.VerticalCenter | TextFormatFlags.HorizontalCenter | TextFormatFlags.EndEllipsis | TextFormatFlags.NoPadding);
            using var accent = new SolidBrush(paused ? Color.SandyBrown : Color.Turquoise);
            g.FillEllipse(accent, U(11), U(12), U(8), U(8));
            DrawLabel(paused ? en ? "LiteCUA   ·   Resume" : "LiteCUA 已暂停  ·  继续" :
                en ? "LiteCUA is in control" : "LiteCUA 正在控制电脑", U(23), Width-U(virtualScreen ? 175 : 112), Color.White);
            if (virtualScreen) DrawLabel(visiblePreview ? en ? "Hide" : "隐藏预览" : en ? "Preview" : "显示预览",
                Width-U(150), U(65), Color.PaleTurquoise);
            DrawLabel((registered ? "Esc " : "") + (en ? "Stop" : "停止"), Width-U(84), U(79), Color.LightSalmon);
        }
    }
}
