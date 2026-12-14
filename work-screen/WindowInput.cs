using System.Runtime.InteropServices;
using static LiteControl.Problem;
using static ScreenLab.Native;

namespace LiteControl;

internal static partial class Messages
{
    [StructLayout(LayoutKind.Sequential)]
    struct ThreadInfo
    {
        public uint Size, Flags;
        public nint Active, Focus, Capture, MenuOwner, MoveSize, Caret;
        public Rect CaretBounds;
    }
    [DllImport("user32")] static extern bool GetGUIThreadInfo(uint id, ref ThreadInfo info);
    [DllImport("user32")] static extern uint MapVirtualKeyW(uint code, uint map);

    static readonly Dictionary<string, Keys> Navigation = new(StringComparer.OrdinalIgnoreCase)
    {
        ["Enter"] = Keys.Enter, ["Tab"] = Keys.Tab, ["Backspace"] = Keys.Back,
        ["Delete"] = Keys.Delete, ["Escape"] = Keys.Escape, ["Space"] = Keys.Space,
        ["Home"] = Keys.Home, ["End"] = Keys.End, ["PageUp"] = Keys.PageUp, ["PageDown"] = Keys.PageDown,
        ["Left"] = Keys.Left, ["Right"] = Keys.Right, ["Up"] = Keys.Up, ["Down"] = Keys.Down
    };

    static nint KeyRecipient(Target t)
    {
        var info = new ThreadInfo { Size = (uint)Marshal.SizeOf<ThreadInfo>() };
        uint thread = GetWindowThreadProcessId(t.H, out _);
        Check(thread != 0 && GetGUIThreadInfo(thread, ref info), "target_unavailable", "Window thread unavailable.");
        // A UI thread can own several documents or a modal dialog.
        if (info.Focus == 0) return t.H;
        Check(Pid(info.Focus) == t.Id && GetAncestor(info.Focus, 2) == t.H && Win.IsWindowEnabled(info.Focus),
            "focus_elsewhere", "The active control belongs to another window. Capture the intended window.");
        return info.Focus;
    }

    internal static async Task<string> Key(Target t, Request req, Action begin, Action verify)
    {
        string name = req.Need("key");
        if (!Navigation.TryGetValue(name, out var key))
        {
            int f = 0;
            Check(name.StartsWith('F') && int.TryParse(name.AsSpan(1), out f) && f is >= 1 and <= 12,
                "invalid_key", "Use a single navigation key or F1 through F12.");
            key = Keys.F1 + (f - 1);
        }
        var recipient = KeyRecipient(t);
        int bits = 1 | ((int)MapVirtualKeyW((uint)key, 0) << 16);
        if (key is >= Keys.PageUp and <= Keys.Down or Keys.Delete) bits |= 1 << 24;
        begin();
        Send(recipient, 0x100, (int)key, bits);
        try { await Task.Delay(35); verify(); }
        finally
        {
            if (t.Live && Pid(recipient) == t.Id && GetAncestor(recipient, 2) == t.H)
                Send(recipient, 0x101, (int)key, bits | unchecked((int)0xc0000000));
        }
        return "unverified";
    }

    internal static async Task<string> Button(Target t, Request req, Action begin, Action verify)
    {
        Point screen = Absolute(t, PointOf(req));
        nint child = Recipient(t, screen);
        int local = Packed(Win.Local(child, screen));
        bool right = req.Command == "right_click";
        begin();
        Send(child, 0x200, 0, local);
        for (int i = 0; i < (right ? 1 : 2); i++)
        {
            await Task.Delay(35);
            verify();
            Check(Recipient(t, screen) == child, "target_changed", "Control changed between clicks.");
            Send(child, right ? 0x204u : i == 0 ? 0x201u : 0x203u, right ? 2 : 1, local);
            try { await Task.Delay(30); verify(); }
            finally
            {
                if (t.Live && Pid(child) == t.Id && GetAncestor(child, 2) == t.H)
                    Send(child, right ? 0x205u : 0x202u, 0, local);
            }
        }
        return "unverified";
    }
}
