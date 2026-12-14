using System.Drawing.Drawing2D;
using System.Text.Json;
using ScreenLab;

namespace LiteControl;

internal sealed class SetupWindow : Form
{
    static readonly Color Ink = Color.FromArgb(22, 44, 65);
    static readonly Color Muted = Color.FromArgb(78, 102, 121);
    static readonly Color Teal = Color.FromArgb(0, 111, 100);
    static readonly Color Line = Color.FromArgb(218, 228, 235);
    static readonly Color Paper = Color.FromArgb(245, 248, 251);
    static readonly Color Soft = Color.FromArgb(222, 246, 240);
    readonly List<ActionButton> actions = [];
    readonly ToolTip tip = new();
    readonly Icon? logo = Icon.ExtractAssociatedIcon(Bundle.Exe);
    Client[] clients = [];
    Topology.Report? display;
    string status = "";
    string? error;
    bool busy;
    readonly System.Windows.Forms.Timer devices = new() { Interval = 600 };
    bool desktopChanged;
    float scale;
    static string T(string zh, string en) => Bundle.English ? en : zh;
    int U(float value) => (int)Math.Round(value * scale);
    Rectangle Box(int x, int y, int w, int h) => new(U(x), U(y), U(w), U(h));
    const int W = 652, H = 556;

    internal SetupWindow()
    {
        Text = "LiteCUA";
        Icon = logo;
        BackColor = Paper;
        StartPosition = FormStartPosition.CenterScreen;
        FormBorderStyle = FormBorderStyle.FixedSingle;
        MaximizeBox = false;
        AutoScaleMode = AutoScaleMode.None;
        DoubleBuffered = true;
        LayoutForDpi(DeviceDpi);
        Shown += async (_, _) => await Run(() => null);
        devices.Tick += async (_, _) =>
        {
            if (!desktopChanged || busy || WindowState == FormWindowState.Minimized) return;
            desktopChanged = false;
            await Run(() => null);
        };
        devices.Start();
    }

    protected override void WndProc(ref Message m)
    {
        if (m.Msg == 0x007e) desktopChanged = true; // WM_DISPLAYCHANGE
        base.WndProc(ref m);
    }

    void LayoutForDpi(int dpi)
    {
        var work = Screen.PrimaryScreen!.WorkingArea;
        scale = Math.Min(dpi / 96f, Math.Min((work.Width-22f)/W, (work.Height-56f)/H));
        ClientSize = new(U(W), U(H));
    }

    protected override void OnDpiChanged(DpiChangedEventArgs e)
    {
        base.OnDpiChanged(e);
        scale = e.DeviceDpiNew / 96f;
        ClientSize = new(U(W), U(H));
        Buttons();
    }

    protected override void OnFormClosing(FormClosingEventArgs e)
    {
        if (busy && e.CloseReason == CloseReason.UserClosing) e.Cancel = true;
        base.OnFormClosing(e);
    }

    async Task Run(Func<string?> task)
    {
        if (busy) return;
        busy = true;
        error = null;
        status = T("正在检查…", "Checking…");
        foreach (var button in actions) button.Enabled = false;
        Invalidate();
        try
        {
            var result = await Task.Run(() =>
            {
                string? message = task();
                return (message, clients: new Integration().Clients(), display: Topology.Diagnose());
            });
            clients = result.clients;
            display = result.display;
            status = result.message ?? T("接入后，在客户端新建会话即可使用。", "Open a new chat in the connected client to use LiteCUA.");
        }
        catch (Exception e)
        {
            error = e.Message;
            status = T("操作未完成，请查看检测详情。", "Could not finish. Click for details.");
            MessageBox.Show(this, error, "LiteCUA", MessageBoxButtons.OK, MessageBoxIcon.Information);
            try { clients = new Integration().Clients(); display = Topology.Diagnose(); }
            catch (Exception refresh) { error = refresh.Message; }
        }
        finally
        {
            busy = false;
            Buttons();
        }
    }

    void ClientAction(string action, string name)
    {
        _ = Run(() =>
        {
            using var response = JsonDocument.Parse(Wire.Encode(Integration.Apply(action, name, false)));
            var data = response.RootElement;
            if (!data.GetProperty("ok").GetBoolean())
                throw new InvalidOperationException(string.Join("\n", data.GetProperty("results").EnumerateArray()
                    .Where(r => !r.GetProperty("ok").GetBoolean()).Select(r => r.GetProperty("client").GetString() + " · " + r.GetProperty("error").GetString())));
            return action == "uninstall" ? T("已断开接入。其他客户端的配置已保留。", "Disconnected. Other clients keep their settings.") :
                T("接入成功。重启客户端后，新会话可以使用 LiteCUA。", "Connected. Restart the client and open a new chat.");
        });
    }

    void DriverAction(string operation)
    {
        if (operation == "remove" && MessageBox.Show(this,
            T("此驱动也供 Hermes Lite 使用。确定卸载工作屏驱动？", "Hermes Lite shares this driver. Uninstall it for both apps?"),
            "LiteCUA", MessageBoxButtons.YesNo, MessageBoxIcon.Question) != DialogResult.Yes) return;
        _ = Run(() =>
        {
            if (Worker.Running()) throw new InvalidOperationException(T("请先结束当前电脑控制任务。", "Finish the active task first."));
            VirtualDisplay.Manage(operation).GetAwaiter().GetResult();
            if (operation is "restart" or "repair" && VirtualDisplay.Instance is string id && !Worker.Running() && Topology.Diagnose().State == "active")
                Topology.Hide(id).GetAwaiter().GetResult();
            return T("驱动操作完成。", "Display driver operation completed.");
        });
    }

    void Buttons()
    {
        SuspendLayout();
        tip.RemoveAll();
        foreach (var b in actions) b.Dispose();
        actions.Clear();
        void Add(int x, int y, int w, string text, Action click, bool solid = false, string? hint = null)
        {
            var button = new ActionButton(text, solid, scale) { Bounds = Box(x, y, w, 31), BackColor = y is 124 or >= 247 and < 480 ? Color.White : Paper };
            button.Click += (_, _) => click();
            if (hint != null) tip.SetToolTip(button, hint);
            Controls.Add(button); actions.Add(button);
        }
        Add(522, 30, 98, T("重新检测", "Refresh"), () => _ = Run(() => null));
        if (display != null)
        {
            if (display.Instance == null) Add(490, 124, 112, T("安装驱动", "Install driver"), () => DriverAction("install"), true);
            else
            {
                Add(517, 124, 85, T("卸载", "Uninstall"), () => DriverAction("remove"));
                if (display.CanRepair) Add(397, 124, 110, T("修复驱动", "Repair"), () => DriverAction("repair"));
                else if (display.CanRestart && display.State != "ready") Add(397, 124, 110, T("重启驱动", "Restart"), () => DriverAction("restart"));
            }
        }
        if (clients.Any(c => c.Detected && !c.Installed))
            Add(458, 191, 162, T("接入已检测的客户端", "Connect detected"), () => ClientAction("install", "detected"), true);
        else if (clients.Any(c => c.Installed))
            Add(458, 191, 162, T("更新已接入的技能", "Update connections"), () => ClientAction("update", "all"), true);
        for (int i = 0; i < clients.Length; i++)
        {
            var client = clients[i];
            int y = 247 + i * 64;
            if (client.Installed) Add(426, y, 82, T("更新", "Update"), () => ClientAction("update", client.Name));
            Add(516, y, 86, client.Installed ? T("断开", "Remove") : T("接入", "Connect"),
                () => ClientAction(client.Installed ? "uninstall" : "install", client.Name), false, client.Config + "\n" + client.Skill);
        }
        Add(510, 504, 110, T("检测详情", "Details"), () =>
        {
            string description = error ?? display?.Summary ?? status;
            MessageBox.Show(this, description + "\n\n" + string.Join("\n", clients.Select(c => c.Title + " · " + c.Config)),
                "LiteCUA", MessageBoxButtons.OK, MessageBoxIcon.Information);
        });
        ResumeLayout();
        Invalidate();
    }

    static GraphicsPath Rounded(Rectangle r, int radius)
    {
        var path = new GraphicsPath();
        int d = Math.Max(2, radius*2);
        path.AddArc(r.Left,r.Top,d,d,180,90); path.AddArc(r.Right-d,r.Top,d,d,270,90);
        path.AddArc(r.Right-d,r.Bottom-d,d,d,0,90); path.AddArc(r.Left,r.Bottom-d,d,d,90,90);
        path.CloseFigure();
        return path;
    }

    protected override void OnPaint(PaintEventArgs e)
    {
        base.OnPaint(e);
        var g = e.Graphics;
        g.SmoothingMode = SmoothingMode.AntiAlias;
        void Label(string text, int x, int y, int w, int h, int size, Color color, bool bold = false, bool center = false)
        {
            using var font = new Font(Bundle.English ? "Segoe UI" : "Microsoft YaHei UI", U(size),
                bold ? FontStyle.Bold : FontStyle.Regular, GraphicsUnit.Pixel);
            TextRenderer.DrawText(g, text, font, Box(x,y,w,h), color, TextFormatFlags.VerticalCenter |
                TextFormatFlags.NoPadding | TextFormatFlags.SingleLine | TextFormatFlags.EndEllipsis |
                (center ? TextFormatFlags.HorizontalCenter : TextFormatFlags.Left));
        }
        void Panel(Rectangle box)
        {
            using var shape = Rounded(box, U(12));
            using var line = new Pen(Line);
            g.FillPath(Brushes.White, shape); g.DrawPath(line, shape);
        }
        if (logo != null) g.DrawIcon(logo, Box(30,22,50,50));
        Label("LiteCUA", 94,18,118,34,24,Ink,true);
        Label("v" + Bundle.Version,212,21,165,30,12,Muted);
        Label(T("让 AI 使用工作屏，主屏留给你。", "A work screen for your agent. Your screen stays yours."),95,50,417,22,13,Muted);
        Panel(Box(30,96,590,86));
        using var icon = new Pen(Teal, U(2));
        using var body = Rounded(Box(51,125,29,20),U(3));
        g.DrawPath(icon,body); g.DrawLine(icon,U(65),U(145),U(65),U(151)); g.DrawLine(icon,U(56),U(151),U(74),U(151));
        Label(T("Windows 工作屏","Windows work screen"),98,111,285,26,16,Ink,true);
        string hint = display?.State switch
        {
            "ready" => T("驱动已就绪，任务开始时自动开启。", "Ready · Starts with a task"),
            "active" => T("工作屏正在使用。","Work screen active"),
            "driver_required" => T("首次安装需要管理员权限。","Administrator access needed for installation"),
            null => T("正在检测显示设备…", "Checking displays…"),
            _ => T("请查看检测详情。", "See the display report for details.")
        };
        Label(hint,98,139,370,25,13,display?.State is "ready" or "active" ? Teal : Muted);
        Label(T("AI 客户端", "AI clients"),31,187,230,39,16,Ink,true);
        Panel(Box(30,230,590,256));
        for (int i = 0; i < clients.Length; i++)
        {
            var c = clients[i]; int y = 230+64*i;
            if (i > 0) { using var pen = new Pen(Line); g.DrawLine(pen, U(50), U(y), U(600), U(y)); }
            Color[] palette = [Color.FromArgb(213,240,247), Color.FromArgb(255,231,215), Color.FromArgb(230,233,240), Color.FromArgb(220,232,255)];
            using var plate = new SolidBrush(palette[i]);
            using var block = Rounded(Box(49,y+15,34,34),U(8));
            g.FillPath(plate,block);
            DrawMark(g, i, U(66), U(y + 32));
            Label(c.Title,98,y+9,305,24,15,Ink,true);
            Label(c.Installed ? T("已接入 · Skill + MCP","Connected · Skill + MCP") : c.Detected ?
                T("已检测到","Detected") : T("未检测到，可手动接入","Not detected · Manual setup available"),
                98,y+32,315,21,12,c.Installed ? Teal : Muted);
        }
        Label(status,32,501,469,36,12,error == null ? Muted : Color.Firebrick);
    }

    void DrawMark(Graphics g, int index, int x, int y)
    {
        var saved = g.Save();
        g.TranslateTransform(x, y);
        g.ScaleTransform(scale, scale);
        using var pen = new Pen(Ink, 2.1f) { StartCap = LineCap.Round, EndCap = LineCap.Round };
        switch (index)
        {
            case 0:
                pen.Color = Color.FromArgb(15, 98, 126);
                g.DrawLines(pen, new Point[] { new(-7,-5), new(-2,0), new(-7,5) });
                g.DrawLine(pen, 1, 5, 8, 5);
                break;
            case 1:
                pen.Color = Color.FromArgb(183, 78, 39);
                for (int i = 0; i < 12; i++)
                {
                    g.DrawLine(pen, 0, 0, i % 2 == 0 ? 9 : 7, 0);
                    g.RotateTransform(30);
                }
                break;
            case 2:
                using (var fill = new SolidBrush(Ink))
                    g.FillRectangle(fill, -8,-9,16,18);
                g.FillRectangle(Brushes.White,-4,-5,8,10);
                break;
            case 3:
                pen.Color = Color.FromArgb(49, 93, 205);
                g.DrawArc(pen, -8,-9,16,16,155,230);
                g.DrawArc(pen, -8,-6,16,14,-20,225);
                g.DrawLine(pen,-8,2,6,-3);
                break;
        }
        g.Restore(saved);
    }

    protected override void Dispose(bool disposing)
    {
        if (disposing) { devices.Dispose(); tip.Dispose(); logo?.Dispose(); }
        base.Dispose(disposing);
    }

    sealed class ActionButton : Button
    {
        readonly bool solid;
        bool hover;
        internal ActionButton(string label, bool solid, float scale)
        {
            this.solid = solid;
            Text = AccessibleName = label;
            Cursor = Cursors.Hand;
            FlatStyle = FlatStyle.Flat;
            FlatAppearance.BorderSize = 0;
            Font = new Font(Bundle.English ? "Segoe UI" : "Microsoft YaHei UI", 13 * scale, FontStyle.Regular, GraphicsUnit.Pixel);
        }
        protected override void OnMouseEnter(EventArgs e) { hover = true; Invalidate(); base.OnMouseEnter(e); }
        protected override void OnMouseLeave(EventArgs e) { hover = false; Invalidate(); base.OnMouseLeave(e); }
        protected override void OnPaint(PaintEventArgs e)
        {
            var g = e.Graphics; g.Clear(BackColor); g.SmoothingMode = SmoothingMode.AntiAlias;
            using var shape = Rounded(new(0,0,Width-1,Height-1),Math.Max(4,Height/4));
            using var fill = new SolidBrush(solid ? hover ? Color.FromArgb(0,89,81) : Teal : hover ? Soft : Color.FromArgb(238,243,247));
            g.FillPath(fill,shape);
            TextRenderer.DrawText(g, Text, Font, ClientRectangle, Enabled ? solid ? Color.White : Ink : Color.Gray,
                TextFormatFlags.HorizontalCenter | TextFormatFlags.VerticalCenter | TextFormatFlags.NoPadding);
            if (Focused && ShowFocusCues) ControlPaint.DrawFocusRectangle(g,Rectangle.Inflate(ClientRectangle,-4,-4));
        }
    }
}
