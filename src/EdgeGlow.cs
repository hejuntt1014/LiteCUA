using System.Drawing.Imaging;
using System.Runtime.InteropServices;

namespace LiteControl;

// The four click-through strips use Lite's cubic opacity falloff in physical
// pixels. Build once per display geometry; the preview timer never paints them.
internal sealed class EdgeGlow : NativeWindow, IDisposable
{
    [DllImport("user32")] static extern bool SetWindowDisplayAffinity(nint hwnd, uint mode);
    [DllImport("user32")] static extern bool ShowWindow(nint hwnd, int command);
    [DllImport("user32")] static extern bool UpdateLayeredWindow(nint h, nint dest, ref Point position,
        ref Size size, nint source, ref Point origin, uint key, ref uint blend, uint flags);
    [DllImport("gdi32")] static extern nint CreateCompatibleDC(nint dc);
    [DllImport("gdi32")] static extern nint SelectObject(nint dc, nint bitmap);
    [DllImport("gdi32")] static extern bool DeleteObject(nint bitmap);
    [DllImport("gdi32")] static extern bool DeleteDC(nint dc);

    internal static IEnumerable<Rectangle> Strips(Rectangle area, int depth)
    {
        yield return new(area.Left, area.Top, area.Width, depth);
        yield return new(area.Left, area.Bottom-depth, area.Width, depth);
        if (area.Height > depth*2)
        {
            yield return new(area.Left, area.Top+depth, depth, area.Height-depth*2);
            yield return new(area.Right-depth, area.Top+depth, depth, area.Height-depth*2);
        }
    }

    internal static int Pixel(int x, int y, int w, int h, int depth)
    {
        static double Weight(int d, int depth)
        {
            double f = Math.Max(0, 1 - (double)d / depth);
            return f * f * f;
        }
        double a = Weight(Math.Min(x,w-1-x), depth);
        double b = Weight(Math.Min(y,h-1-y), depth);
        double opacity = .8 * (a + b - a*b);
        double t = ((double)x/w + (double)y/h)*.5;
        int Channel(int start, int end) => (int)Math.Round((start + (end-start)*t)*opacity);
        return (int)Math.Round(opacity*255) << 24 | Channel(28,55) << 16 | Channel(199,123) << 8 | Channel(175,234);
    }

    internal EdgeGlow(Rectangle screen, Rectangle strip, int depth)
    {
        var size = strip.Size;
        var position = strip.Location;
        using var bitmap = new Bitmap(size.Width, size.Height, PixelFormat.Format32bppPArgb);
        var bits = bitmap.LockBits(new Rectangle(Point.Empty, size), ImageLockMode.WriteOnly, bitmap.PixelFormat);
        try
        {
            var row = new int[size.Width];
            for (int y = 0; y < size.Height; y++)
            {
                for (int x = 0; x < size.Width; x++)
                    row[x] = Pixel(x+strip.Left-screen.Left, y+strip.Top-screen.Top, screen.Width, screen.Height, depth);
                Marshal.Copy(row, 0, bits.Scan0 + y*bits.Stride, row.Length);
            }
        }
        finally { bitmap.UnlockBits(bits); }
        CreateHandle(new CreateParams
        {
            X = strip.X, Y = strip.Y, Width = size.Width, Height = size.Height,
            Style = unchecked((int)0x80000000), ExStyle = 0x080800a8
        });
        var handle = bitmap.GetHbitmap(Color.FromArgb(0));
        var dc = CreateCompatibleDC(0);
        var old = SelectObject(dc, handle);
        try
        {
            Point origin = default;
            uint blend = 0x01ff0000;
            SetWindowDisplayAffinity(Handle, 0x11);
            if (UpdateLayeredWindow(Handle, 0, ref position, ref size, dc, ref origin, 0, ref blend, 2))
                ShowWindow(Handle, 4);
        }
        finally { SelectObject(dc, old); DeleteObject(handle); DeleteDC(dc); }
    }

    public void Dispose() => DestroyHandle();
}
