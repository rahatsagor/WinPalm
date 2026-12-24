using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text;

namespace WinPalm.Services;

/// Moves a normal app window between monitors while control is allowed.
internal sealed class WindowManagement(AppCatalog apps)
{
  private sealed record DisplayTarget(string Id, string Name, int Width, int Height, bool Main, WindowLayout.RectI Bounds, WindowLayout.RectI Usable);
  private readonly object moves = new();

  internal object Displays(string? appId)
  {
    var screens = Monitors();
    string? currentDisplayId = null;
    if (screens.Count > 1 && !string.IsNullOrWhiteSpace(appId))
    {
      var window = apps.ForegroundOrMainWindow(appId);
      if (window != 0 && !Win32.IsIconic(window) && Win32.GetWindowRect(window, out var rect))
      {
        var frame = new WindowLayout.RectI(rect.Left, rect.Top, rect.Right, rect.Bottom);
        var index = WindowLayout.CurrentDisplayIndex(frame, screens.Select(s => s.Bounds).ToArray());
        if (index is { } i) currentDisplayId = screens[i].Id;
      }
    }
    return new
    {
      displays = screens.Select(s => new { id = s.Id, name = s.Name, width = (uint)Math.Max(0, s.Width), height = (uint)Math.Max(0, s.Height), main = s.Main }).ToArray(),
      currentDisplayId
    };
  }

  internal string? Move(ulong session, string appId, string displayId)
  {
    lock (moves)
    {
      if (!CanMove(session)) return "Control was paused or unavailable.";
      var window = apps.ForegroundOrMainWindow(appId);
      if (window == 0) return "Open the app on this PC, then try again.";
      if (Win32.IsIconic(window)) return "Restore the minimized window, then try again.";
      if (Win32.IsHungAppWindow(window)) return "That window isn't responding right now.";
      if (!Win32.GetWindowRect(window, out var rect)) return "This window can't be moved by WinPalm.";
      var frame = new WindowLayout.RectI(rect.Left, rect.Top, rect.Right, rect.Bottom);

      var screens = Monitors();
      var target = screens.FirstOrDefault(s => string.Equals(s.Id, displayId, StringComparison.Ordinal));
      if (target is null) return "That display is no longer connected. Choose an available display.";

      var currentIndex = WindowLayout.CurrentDisplayIndex(frame, screens.Select(s => s.Bounds).ToArray());
      if (currentIndex is { } i && string.Equals(screens[i].Id, displayId, StringComparison.Ordinal))
        return "The window is already on that display.";

      var wasMaximized = Win32.IsZoomed(window);
      if (!CanMove(session)) return "Control was paused or unavailable.";

      if (wasMaximized)
      {
        Win32.ShowWindow(window, 4); // SW_SHOWNOACTIVATE
        if (Win32.IsZoomed(window)) Win32.ShowWindow(window, 9); // SW_RESTORE
      }
      try
      {
        if (wasMaximized)
        {
          if (Win32.IsZoomed(window) || !Win32.GetWindowRect(window, out var restored))
            return "Windows couldn’t restore the window for moving.";
          frame = new WindowLayout.RectI(restored.Left, restored.Top, restored.Right, restored.Bottom);
        }
        // Moving between monitors can resize the window in response to a DPI change.
        for (var attempt = 0; attempt < 2; attempt++)
        {
          var destination = WindowLayout.ComputeMoveBounds(frame, target.Usable);
          if (destination == frame) break;
          if (!CanMove(session)) return "Control was paused or unavailable.";
          if (!Win32.SetWindowPos(window, 0, destination.Left, destination.Top, destination.Width, destination.Height, 0x0014))
            return "Windows couldn’t move this window. If it runs as administrator, move it on this PC.";
          if (!Win32.GetWindowRect(window, out var after)) return "Windows couldn’t confirm the move.";
          frame = new WindowLayout.RectI(after.Left, after.Top, after.Right, after.Bottom);
        }
        if (WindowLayout.CurrentDisplayIndex(frame, screens.Select(s => s.Bounds).ToArray()) is not { } index || screens[index].Id != target.Id)
          return "The window did not move to the selected display.";
      }
      finally
      {
        if (wasMaximized) Win32.ShowWindow(window, 3); // SW_MAXIMIZE
      }
      return null;
    }
  }

  private static bool CanMove(ulong session)
  {
    try { return CoreBridge.Call(new { op = "canMoveWindow", id = session }).GetBoolean(); }
    catch (Exception error) { Diagnostics.Record(error); return false; }
  }

  /// Matches `core/src/display_windows.rs` monitor ID hashing so IDs returned
  /// by WindowDisplays match DisplayInfo IDs.
  private static List<DisplayTarget> Monitors()
  {
    var result = new List<DisplayTarget>();
    Win32.EnumDisplayMonitors(0, 0, (monitor, _, _, _) =>
    {
      var info = new Win32.MonitorInfoEx { Size = Marshal.SizeOf<Win32.MonitorInfoEx>() };
      if (!Win32.GetMonitorInfoW(monitor, ref info)) return true;

      var deviceName = info.DeviceName ?? "";
      var displayDevice = new Win32.DisplayDevice { Size = Marshal.SizeOf<Win32.DisplayDevice>() };
      var enumerated = Win32.EnumDisplayDevicesW(deviceName, 0, ref displayDevice, 1);
      var identity = enumerated && !string.IsNullOrEmpty(displayDevice.DeviceID)
        ? displayDevice.DeviceID
        : $"{deviceName}:{(ulong)monitor:x}";
      var digest = SHA256.HashData(Encoding.UTF8.GetBytes(identity));
      var id = Convert.ToHexString(digest[..16]).ToLowerInvariant();
      var shortName = deviceName.Replace(@"\\.\", "");
      var name = enumerated && !string.IsNullOrWhiteSpace(displayDevice.DeviceString)
        ? $"{displayDevice.DeviceString} · {shortName}"
        : shortName;
      var bounds = new WindowLayout.RectI(info.Monitor.Left, info.Monitor.Top, info.Monitor.Right, info.Monitor.Bottom);
      var usable = new WindowLayout.RectI(info.Work.Left, info.Work.Top, info.Work.Right, info.Work.Bottom);
      var isMain = (info.Flags & 1) != 0; // MONITORINFOF_PRIMARY
      result.Add(new DisplayTarget(id, name, bounds.Width, bounds.Height, isMain, bounds, usable));
      return true;
    }, 0);
    result.Sort((a, b) =>
    {
      var mainCmp = b.Main.CompareTo(a.Main);
      return mainCmp != 0 ? mainCmp : string.Compare(a.Name, b.Name, StringComparison.Ordinal);
    });
    return result;
  }
}
