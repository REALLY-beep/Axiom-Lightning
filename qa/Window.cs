// Only capture the client area of this test process. No desktop fallback.
using System;
using System.Runtime.InteropServices;

public static class LightningWindow
{
    [StructLayout(LayoutKind.Sequential)]
    public struct Rect { public int Left, Top, Right, Bottom; }
    [DllImport("user32")] static extern int GetWindowThreadProcessId(IntPtr w, out int pid);
    [DllImport("user32")] static extern bool GetClientRect(IntPtr w, out Rect r);
    [DllImport("user32")] public static extern bool IsWindowVisible(IntPtr w);
    [DllImport("user32")] static extern bool PrintWindow(IntPtr w, IntPtr dc, uint flags);
    [DllImport("user32")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr mode);

    public static Rect Bounds(IntPtr window, int pid) {
        if (GetWindowThreadProcessId(window, out int owner) == 0 || owner != pid
            || !GetClientRect(window, out Rect rect) || rect.Right < 320 || rect.Bottom < 240)
            throw new InvalidOperationException("Missing Lightning test window");
        return rect;
    }
    public static void Capture(IntPtr window, int pid, IntPtr dc) {
        Bounds(window, pid);
        if (!PrintWindow(window, dc, 3))
            throw new InvalidOperationException("PrintWindow failed");
    }
}
