using System.Runtime.InteropServices;
namespace WinPalm.Services;

/// Tells input from this PC's own devices apart from the events WinPalm sends
/// for a phone, so a phone cannot approve itself. Windows doesn't report which
/// process sent an input message, so WinPalm recognizes its own input by the
/// marker it puts on every event.
internal static class InputOrigin
{
  // Matches EVENT_MARKER in core/src/input/mod.rs.
  internal const long Marker = 0x5750_4C4D;
  [DllImport("user32.dll")] private static extern nint GetMessageExtraInfo();
  // Replaced in tests.
  internal static Func<nint> CurrentExtraInfo = () => OperatingSystem.IsWindows() ? GetMessageExtraInfo() : 0;
  internal static bool IsFromWinPalm(nint extraInfo) => InputOriginPolicy.IsFromWinPalm((nuint)extraInfo, (ulong)Marker);
  /// Only valid while the window is handling the click or key message.
  private static bool lastRemote;
  internal static void Observe(int message)
  {
    if (InputOriginPolicy.TracksInputMessage(message)) lastRemote = IsFromWinPalm(CurrentExtraInfo());
  }
  internal static bool CurrentIsFromWinPalm => lastRemote || IsFromWinPalm(CurrentExtraInfo());
  /// Whether the input being handled may turn something on, given whether the
  /// owner lets paired devices approve requests.
  internal static bool MayGrant(bool devicesMayApprove) => InputOriginPolicy.MayGrant(devicesMayApprove, CurrentIsFromWinPalm);
}
