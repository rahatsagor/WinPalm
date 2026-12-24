using System.Runtime.InteropServices;
using System.Text;
namespace WinPalm.Services;

internal static class Win32
{
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] internal static extern uint RegisterWindowMessageW(string name);
  internal delegate bool EnumWindowsProc(nint window, nint data);
  [DllImport("user32.dll")] internal static extern bool EnumWindows(EnumWindowsProc callback, nint data);
  [DllImport("user32.dll")] internal static extern bool IsWindowVisible(nint window);
  [DllImport("user32.dll")] internal static extern bool IsIconic(nint window);
  [DllImport("user32.dll")] internal static extern bool IsZoomed(nint window);
  [DllImport("user32.dll")] internal static extern nint GetForegroundWindow();
  [DllImport("user32.dll")] internal static extern nuint GetMessageExtraInfo();
  [DllImport("user32.dll")] internal static extern uint GetWindowThreadProcessId(nint window, out uint pid);
  [DllImport("user32.dll")] internal static extern bool SetForegroundWindow(nint window);
  [DllImport("user32.dll")] internal static extern bool ShowWindow(nint window, int command);
  [DllImport("user32.dll")] internal static extern bool ShowWindowAsync(nint window, int command);
  [DllImport("user32.dll")] internal static extern bool GetWindowRect(nint window, out Rect rect);
  [DllImport("user32.dll")] internal static extern bool SetWindowPos(nint window, nint insertAfter, int x, int y, int width, int height, uint flags);
  [DllImport("user32.dll")] internal static extern nint GetAncestor(nint window, uint flags);
  [DllImport("user32.dll")] internal static extern bool IsHungAppWindow(nint window);
  [StructLayout(LayoutKind.Sequential)] internal struct PointI { internal int X, Y; }
  [DllImport("user32.dll")] private static extern nint MonitorFromPoint(PointI point, uint flags);
  [DllImport("shcore.dll")] private static extern int GetDpiForMonitor(nint monitor, int dpiType, out uint dpiX, out uint dpiY);
  internal static float DpiScaleAt(Point point)
  {
    try
    {
      var monitor = MonitorFromPoint(new PointI { X = point.X, Y = point.Y }, 2); // MONITOR_DEFAULTTONEAREST
      if (monitor != 0 && GetDpiForMonitor(monitor, 0, out var x, out _) >= 0 && x is >= 48 and <= 960)
        return x / 96f;
    }
    catch (Exception error) when (error is DllNotFoundException or EntryPointNotFoundException) { }
    return 1f;
  }
  internal delegate bool MonitorEnumProc(nint monitor, nint hdc, nint rect, nint data);
  [DllImport("user32.dll")] internal static extern bool EnumDisplayMonitors(nint hdc, nint clip, MonitorEnumProc callback, nint data);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] internal static extern bool GetMonitorInfoW(nint monitor, ref MonitorInfoEx info);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] internal static extern bool EnumDisplayDevicesW(string? device, uint index, ref DisplayDevice displayDevice, uint flags);
  [StructLayout(LayoutKind.Sequential)] internal struct Rect { internal int Left, Top, Right, Bottom; }
  [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
  internal struct MonitorInfoEx
  {
    internal int Size;
    internal Rect Monitor;
    internal Rect Work;
    internal uint Flags;
    [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)] internal string DeviceName;
  }
  [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
  internal struct DisplayDevice
  {
    internal int Size;
    [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)] internal string DeviceName;
    [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 128)] internal string DeviceString;
    internal uint StateFlags;
    [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 128)] internal string DeviceID;
    [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 128)] internal string DeviceKey;
  }
  [DllImport("user32.dll")] internal static extern bool PostMessageW(nint window, uint message, nint wParam, nint lParam);
  [DllImport("user32.dll")] internal static extern nint SendMessageW(nint window, uint message, nint wParam, nint lParam);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] internal static extern int GetWindowTextW(nint window, StringBuilder text, int length);
  [DllImport("user32.dll")] internal static extern bool LockWorkStation();
  [DllImport("powrprof.dll", SetLastError = true)] internal static extern bool SetSuspendState(bool hibernate, bool force, bool disableWake);
  [DllImport("user32.dll")] internal static extern nint GetKeyboardLayout(uint thread);
  [DllImport("user32.dll")] internal static extern uint MapVirtualKeyExW(uint code, uint type, nint layout);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] internal static extern int ToUnicodeEx(uint vk, uint scan, byte[] state, StringBuilder output, int capacity, uint flags, nint layout);
  [DllImport("user32.dll")] internal static extern uint GetDoubleClickTime();
  [DllImport("user32.dll")] internal static extern short GetAsyncKeyState(int key);
  [DllImport("user32.dll")] internal static extern bool SystemParametersInfoW(uint action, uint parameter, out uint value, uint flags);
  [DllImport("user32.dll")] internal static extern uint SendInput(uint count, Input[] events, int size);
  [StructLayout(LayoutKind.Sequential)] internal struct Input { internal uint Type; internal InputUnion Data; }
  [StructLayout(LayoutKind.Explicit)]
  internal struct InputUnion
  {
    [FieldOffset(0)] internal KeyboardInput Keyboard;
    [FieldOffset(0)] internal MouseInput Mouse;
  }
  [StructLayout(LayoutKind.Sequential)] internal struct KeyboardInput { internal ushort Key, Scan; internal uint Flags, Time; internal nuint Extra; }
  [StructLayout(LayoutKind.Sequential)] internal struct MouseInput { internal int X, Y; internal uint Data, Flags, Time; internal nuint Extra; }
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] private static extern int GetClassNameW(nint window, StringBuilder name, int length);
  [DllImport("user32.dll")] private static extern nint GetWindow(nint window, uint command);
  [DllImport("user32.dll", EntryPoint = "GetWindowLongPtrW")] private static extern nint GetWindowLongPtr(nint window, int index);
  [DllImport("user32.dll")] internal static extern bool AllowSetForegroundWindow(int process);
  [DllImport("dwmapi.dll")] private static extern int DwmGetWindowAttribute(nint window, int attribute, out int value, int size);
  private static readonly string[] ShellClasses = ["Progman", "WorkerW", "Shell_TrayWnd", "Shell_SecondaryTrayWnd", "Windows.UI.Core.CoreWindow"];
  internal static string ClassName(nint window) { var name = new StringBuilder(256); return GetClassNameW(window, name, name.Capacity) > 0 ? name.ToString() : ""; }
  /// The desktop, taskbar and system UI. WM_CLOSE to the desktop opens the
  /// Shut Down Windows dialog, so never treat these as app windows.
  internal static bool IsShellWindow(nint window) => ShellClasses.Contains(ClassName(window), StringComparer.Ordinal);
  /// A window that Alt+Tab would show: visible, uncloaked, unowned and not a
  /// tool window, unless it explicitly asks for a taskbar button.
  internal static bool IsAppWindow(nint window)
  {
    if (!IsWindowVisible(window) || IsShellWindow(window)) return false;
    if (DwmGetWindowAttribute(window, 14, out var cloaked, sizeof(int)) == 0 && cloaked != 0) return false;
    var style = (long)GetWindowLongPtr(window, -20);
    if ((style & 0x40000) != 0) return true; // WS_EX_APPWINDOW
    return (style & 0x80) == 0 && GetWindow(window, 4) == 0; // WS_EX_TOOLWINDOW, GW_OWNER
  }
  /// Windows only lets the process that received the last input take the
  /// foreground. A zero-motion mouse input from this process satisfies that
  /// rule without moving or clicking anything.
  internal static bool Activate(nint window)
  {
    if (IsIconic(window)) ShowWindowAsync(window, 9);
    if (SetForegroundWindow(window)) return true;
    Input[] nudge = [new() { Type = 0, Data = new() { Mouse = new() { Extra = (nuint)InputOrigin.Marker } } }];
    SendInput(1, nudge, Marshal.SizeOf<Input>());
    return SetForegroundWindow(window);
  }
  [DllImport("advapi32.dll", SetLastError = true)] private static extern bool OpenProcessToken(nint process, uint access, out nint token);
  [DllImport("advapi32.dll", SetLastError = true, CharSet = CharSet.Unicode)] private static extern bool LookupPrivilegeValueW(string? system, string name, out long luid);
  [DllImport("advapi32.dll", SetLastError = true)] private static extern bool AdjustTokenPrivileges(nint token, bool disableAll, ref TokenPrivileges state, int length, nint previous, nint returned);
  [DllImport("kernel32.dll")] private static extern nint GetCurrentProcess();
  [DllImport("kernel32.dll")] private static extern bool CloseHandle(nint handle);
  [StructLayout(LayoutKind.Sequential, Pack = 4)] private struct TokenPrivileges { internal uint Count; internal long Luid; internal uint Attributes; }
  /// Sleep needs SeShutdownPrivilege, which standard and administrator
  /// tokens hold but leave disabled.
  internal static bool EnableShutdownPrivilege()
  {
    if (!OpenProcessToken(GetCurrentProcess(), 0x28, out var token)) return false; // TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY
    try
    {
      if (!LookupPrivilegeValueW(null, "SeShutdownPrivilege", out var luid)) return false;
      var state = new TokenPrivileges { Count = 1, Luid = luid, Attributes = 2 }; // SE_PRIVILEGE_ENABLED
      return AdjustTokenPrivileges(token, false, ref state, 0, 0, 0) && Marshal.GetLastWin32Error() == 0;
    }
    finally { CloseHandle(token); }
  }
  internal static bool Key(ushort key)
  {
    var extra = (nuint)InputOrigin.Marker;
    Input[] keys = [new() { Type = 1, Data = new() { Keyboard = new() { Key = key, Extra = extra } } }, new() { Type = 1, Data = new() { Keyboard = new() { Key = key, Flags = 2, Extra = extra } } }];
    return SendInput(2, keys, Marshal.SizeOf<Input>()) == 2;
  }
  [DllImport("user32.dll")] internal static extern bool RegisterHotKey(nint hwnd, int id, uint modifiers, uint key);
  [DllImport("user32.dll")] internal static extern bool UnregisterHotKey(nint hwnd, int id);
  [DllImport("user32.dll")] internal static extern bool ReleaseCapture();
  [DllImport("dwmapi.dll")] internal static extern int DwmSetWindowAttribute(nint window, int attribute, ref int value, int size);

  internal static void ApplyWindowChrome(nint window, Color captionColor, Color borderColor, bool roundCorners = true)
  {
    if (window == 0) return;
    var dark = 1;
    _ = DwmSetWindowAttribute(window, 20, ref dark, sizeof(int));
    if (roundCorners)
    {
      var corner = 2; // DWMWCP_ROUND
      _ = DwmSetWindowAttribute(window, 33, ref corner, sizeof(int));
    }
    var border = ColorTranslator.ToWin32(borderColor);
    _ = DwmSetWindowAttribute(window, 34, ref border, sizeof(int));
    var caption = ColorTranslator.ToWin32(captionColor);
    _ = DwmSetWindowAttribute(window, 35, ref caption, sizeof(int));
  }

  internal static void DragWindow(nint window)
  {
    if (window == 0) return;
    ReleaseCapture();
    _ = SendMessageW(window, 0xA1, 2, 0);
  }
}
