using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;

public static class LightningQaInput
{
    delegate bool WindowCallback(IntPtr window, IntPtr data);
    [DllImport("user32")] static extern bool EnumWindows(WindowCallback callback, IntPtr data);
    [DllImport("user32")] static extern bool EnumChildWindows(IntPtr parent, WindowCallback callback, IntPtr data);
    [DllImport("user32")] static extern uint GetWindowThreadProcessId(IntPtr window, out int pid);
    [DllImport("user32")] static extern IntPtr GetAncestor(IntPtr window, uint flags);
    [DllImport("user32")] static extern IntPtr GetDlgItem(IntPtr window, int id);
    [DllImport("user32", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr window, System.Text.StringBuilder name, int length);
    [DllImport("user32", CharSet = CharSet.Unicode)] static extern IntPtr SendMessageTimeout(IntPtr window, uint message,
        IntPtr wParam, string lParam, uint flags, uint timeout, out IntPtr result);
    [DllImport("user32")] static extern bool PostMessage(IntPtr window, uint message, IntPtr wParam, IntPtr lParam);
    [DllImport("user32")] static extern bool IsWindowVisible(IntPtr window);
    [DllImport("user32")] static extern bool SetForegroundWindow(IntPtr window);
    [DllImport("user32")] static extern IntPtr GetForegroundWindow();

    public static void Focus(IntPtr window, int pid)
    {
        if (GetWindowThreadProcessId(window, out int owner) == 0 || owner != pid)
            throw new InvalidOperationException("The HWND does not belong to the test process.");
        SetForegroundWindow(window);
    }

    public static bool IsForeground(IntPtr window) => GetForegroundWindow() == window;

    public static bool ReplyToTranslation(IntPtr dialog, int pid, bool confirm)
    {
        if (GetWindowThreadProcessId(dialog, out int owner) == 0 || owner != pid) return false;
        var title = new System.Text.StringBuilder(128);
        var kind = new System.Text.StringBuilder(128);
        GetWindowText(dialog, title, title.Capacity);
        GetClassName(dialog, kind, kind.Capacity);
        if (title.ToString() != "Lightning · Перевод на русский" || kind.ToString() != "#32770")
            return false;
        IntPtr item = GetDlgItem(dialog, confirm ? 6 : 7);
        return item != IntPtr.Zero && GetWindowThreadProcessId(item, out int buttonOwner) != 0
            && buttonOwner == pid && PostMessage(item, 0x00F5, IntPtr.Zero, IntPtr.Zero);
    }

    public static bool UpdatePromptVisible(int pid) => FindUpdatePrompt(pid) != IntPtr.Zero;

    public static bool ReplyToFixture(int pid, bool allow)
    {
        IntPtr hwnd = FindUpdatePrompt(pid);
        if (hwnd == IntPtr.Zero) return false;
        IntPtr item = GetDlgItem(hwnd, allow ? 6 : 7);
        return item != IntPtr.Zero && GetWindowThreadProcessId(item, out int owner) != 0 &&
               // Send the selected button command directly to this test dialog.
               // BM_CLICK can be ignored when another application has focus.
               owner == pid && PostMessage(hwnd, 0x0111, (IntPtr)(allow ? 6 : 7), item);
    }

    private static IntPtr FindUpdatePrompt(int pid)
    {
        foreach (IntPtr hwnd in ProcessWindows(pid))
        {
            var title = new System.Text.StringBuilder(128);
            var kind = new System.Text.StringBuilder(128);
            GetWindowText(hwnd, title, title.Capacity);
            GetClassName(hwnd, kind, kind.Capacity);
            if (title.ToString() != "Обновление Axiom Lightning" || kind.ToString() != "#32770")
                continue;
            return hwnd;
        }
        return IntPtr.Zero;
    }
    [DllImport("user32", CharSet = CharSet.Unicode)]
    static extern int GetWindowText(IntPtr hwnd, System.Text.StringBuilder title, int length);

    public static IntPtr[] OwnedWindows(IntPtr root)
    {
        var windows = new List<IntPtr>();
        EnumWindows((window, _) => {
            if (window != root && IsWindowVisible(window) && GetAncestor(window, 3) == root)
                windows.Add(window);
            return true;
        }, IntPtr.Zero);
        return windows.ToArray();
    }

    public static IntPtr[] ProcessWindows(int pid)
    {
        var windows = new List<IntPtr>();
        EnumWindows((window, _) => {
            if (IsWindowVisible(window) && GetWindowThreadProcessId(window, out int owner) != 0 &&
                owner == pid && GetAncestor(window, 3) == window)
                windows.Add(window);
            return true;
        }, IntPtr.Zero);
        return windows.ToArray();
    }

    public static bool CompletePicker(IntPtr root, IntPtr fileNameControl, int pid, string path)
    {
        if (GetWindowThreadProcessId(root, out int owner) == 0 || owner != pid ||
            GetAncestor(fileNameControl, 3) != root)
            throw new InvalidOperationException("The file picker does not belong to the test process.");
        IntPtr dialog = GetAncestor(fileNameControl, 2);
        IntPtr open = GetDlgItem(dialog, 1);
        if (dialog == root || open == IntPtr.Zero)
            return false;

        IntPtr edit = IntPtr.Zero;
        var className = new System.Text.StringBuilder(64);
        GetClassName(fileNameControl, className, className.Capacity);
        if (className.ToString() == "Edit")
            edit = fileNameControl;
        else
            EnumChildWindows(fileNameControl, (window, _) => {
                className.Clear();
                GetClassName(window, className, className.Capacity);
                if (className.ToString() != "Edit")
                    return true;
                edit = window;
                return false;
            }, IntPtr.Zero);
        if (edit == IntPtr.Zero)
            return false;

        if (SendMessageTimeout(edit, 0x000C, IntPtr.Zero, path, 2, 2000, out IntPtr _) == IntPtr.Zero ||
            !PostMessage(open, 0x00F5, IntPtr.Zero, IntPtr.Zero))
            throw new InvalidOperationException("Could not submit the fixture file in the test picker.");
        return true;
    }
}
