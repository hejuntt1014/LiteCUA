using System.Drawing.Drawing2D;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;

namespace LiteControl;

// Windows can report a visible *pen* cursor on the work display while the
// mouse stays on the primary. Keep a locator at the mouse hotspot throughout
// a stroke, without moving the system pointer or touching its display count.
internal sealed class PenCursor : IDisposable
{
    [StructLayout(LayoutKind.Sequential)]
    struct CursorInfo
    {
        internal int Size, Flags;
        internal nint Cursor;
        internal Point Position;
    }
    [DllImport("user32")] static extern bool GetCursorInfo(ref CursorInfo info);
    const int Suppressed = 2;
    readonly System.Windows.Forms.Timer timer = new() { Interval = 15 };
    Marker? marker;
    bool drawing;
    long releaseUntil;

    internal PenCursor() => timer.Tick += (_, _) => Refresh();

    internal void Begin()
    {
        drawing = true;
        Refresh();
        timer.Start();
    }

    internal void End()
    {
        drawing = false;
        // Bridge pen-up and the next stroke. The OS may remain suppressed
        // beyond this interval until the mouse moves again.
        releaseUntil = Environment.TickCount64 + 650;
        Refresh();
    }

    void Refresh()
    {
        var info = new CursorInfo { Size = Marshal.SizeOf<CursorInfo>() };
        bool tracking = drawing || Environment.TickCount64 < releaseUntil;
        if (GetCursorInfo(ref info) && (tracking || (info.Flags & Suppressed) != 0) &&
            Screen.PrimaryScreen is { } primary && primary.Bounds.Contains(info.Position))
        {
            marker ??= new Marker(info.Position);
            marker.At(info.Position, (info.Flags & Suppressed) != 0 || info.Cursor == 0);
            return;
        }
        marker?.Hide();
        if (!tracking) timer.Stop();
    }

    public void Dispose()
    {
        timer.Dispose();
        marker?.DestroyHandle();
    }

    sealed class Marker : NativeWindow
    {
        [DllImport("user32")] static extern bool SetWindowPos(nint h, nint after, int x, int y, int w, int height, uint flags);
        [DllImport("user32")] static extern bool ShowWindow(nint h, int command);
        [DllImport("user32")] static extern bool UpdateLayeredWindow(nint h, nint dest, ref Point position,
            ref Size size, nint source, ref Point origin, uint key, ref uint blend, uint flags);
        [DllImport("gdi32")] static extern nint CreateCompatibleDC(nint dc);
        [DllImport("gdi32")] static extern nint SelectObject(nint dc, nint bitmap);
        [DllImport("gdi32")] static extern bool DeleteObject(nint bitmap);
        [DllImport("gdi32")] static extern bool DeleteDC(nint dc);

        Point? position;
        bool arrow;
        uint dpi;

        internal Marker(Point p)
        {
            CreateHandle(new CreateParams
            {
                X = p.X, Y = p.Y, Width = 1, Height = 1,
                Style = unchecked((int)0x80000000), // WS_POPUP
                ExStyle = 0x080800a0 // NOACTIVATE | TOOLWINDOW | LAYERED | TRANSPARENT
            });
        }

        internal void Hide()
        {
            if (position != null) ShowWindow(Handle, 0);
            position = null;
        }

        internal void At(Point mouse, bool showArrow)
        {
            var currentDpi = Win.GetDpiForWindow(Handle);
            if (position == mouse && dpi == currentDpi && arrow == showArrow) return;
            float scale = Math.Max(1, currentDpi / 96f);
            int radius = (int)Math.Ceiling(24 * scale);
            var location = new Point(mouse.X - radius, mouse.Y - radius);
            if (dpi != currentDpi || arrow != showArrow)
            {
                if (!Draw(location, radius, scale, showArrow)) return;
                dpi = currentDpi;
                arrow = showArrow;
            }
            const uint noSize = 1, noActivate = 0x10, show = 0x40, noOwner = 0x200;
            if (SetWindowPos(Handle, -1, location.X, location.Y, 0, 0, noSize | noActivate | show | noOwner))
                position = mouse;
        }

        bool Draw(Point location, int radius, float scale, bool showArrow)
        {
            using var image = new Bitmap(radius * 2, radius * 2, PixelFormat.Format32bppPArgb);
            using (var g = Graphics.FromImage(image))
            {
                g.SmoothingMode = SmoothingMode.AntiAlias;
                g.TranslateTransform(radius, radius);
                g.ScaleTransform(scale, scale);
                using var dark = new Pen(Color.FromArgb(220, 20, 28, 42), 3);
                using var light = new Pen(Color.White, 1.4f) { LineJoin = LineJoin.Round };
                g.DrawEllipse(dark, -10, -10, 20, 20);
                g.DrawEllipse(light, -10, -10, 20, 20);
                if (showArrow)
                {
                    // Draw our own arrow: the system cursor handle may be empty.
                    PointF[] outline = [new(0, 0), new(1, 17), new(5, 13), new(9, 21),
                        new(12, 19.5f), new(8, 12), new(14, 12)];
                    g.FillPolygon(Brushes.Black, outline);
                    g.DrawPolygon(light, outline);
                }
                else
                {
                    g.FillEllipse(Brushes.Black, -2, -2, 4, 4);
                    g.DrawEllipse(light, -2, -2, 4, 4);
                }
            }

            var bitmap = image.GetHbitmap(Color.FromArgb(0));
            var dc = CreateCompatibleDC(0);
            var previous = SelectObject(dc, bitmap);
            try
            {
                Point origin = default;
                Size size = image.Size;
                uint blend = 0x01ff0000; // AC_SRC_OVER, opacity 255, AC_SRC_ALPHA
                return UpdateLayeredWindow(Handle, 0, ref location, ref size, dc, ref origin, 0, ref blend, 2);
            }
            finally
            {
                SelectObject(dc, previous);
                DeleteObject(bitmap);
                DeleteDC(dc);
            }
        }
    }
}
