using System.Diagnostics;
using System.Globalization;
using System.IO.Compression;
using System.Net;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using System.Runtime.InteropServices;
using WinPalm.Services;
using WinPalm.UI;

if (args is ["--test-child-fail"])
{
  Environment.ExitCode = 1;
  return;
}

if (args is ["--package", var archive, var architecture, var version])
{
  var temporary = Path.Combine(Path.GetTempPath(), "WinPalm-package-check-" + Guid.NewGuid().ToString("N"));
  try
  {
    UpdatePackage.Extract(archive, temporary);
    BundledNotices.Verify(temporary);
    if (OperatingSystem.IsWindows())
    {
      UpdatePackage.ValidateBinaries(temporary, architecture, Version.Parse(version));
      Console.WriteLine($"PASS updater accepts {architecture} package {version}");
    }
    else
    {
      // FileVersionInfo on Unix cannot read a native Windows apphost's
      // version resource. The full version gate runs in the Windows build.
      UpdatePackage.ValidateArchitecture(temporary, architecture);
      Console.WriteLine($"PASS {architecture} archive and PE architecture; Win32 version check requires Windows");
    }
  }
  finally { if (Directory.Exists(temporary)) Directory.Delete(temporary, true); }
  return;
}

var suite = new Tests();
await suite.RunAsync();

sealed class Tests
{
  private int passed;
  private int failed;
  // /var is a macOS symlink; the production updater intentionally rejects
  // linked ancestors, so use the canonical temporary directory there.
  private readonly string root = Path.Combine(OperatingSystem.IsMacOS() ? "/private/tmp" : Path.GetTempPath(), "winpalm-update-tests", Guid.NewGuid().ToString("N"));

  internal async Task RunAsync()
  {
    Directory.CreateDirectory(root);
    try
    {
      Sync("bundled notices resource includes the actual app and dependency families", () => BundledNotices.Verify(AppContext.BaseDirectory));
      Sync("release chooses exact architecture assets", ReleaseSelection);
      Sync("release rejects draft prerelease old and malformed versions", InvalidReleases);
      await Async("release rejects unavailable and foreign URLs", InvalidAssetUrls);
      Sync("checksum enforces filename and 64 hexadecimal characters", Checksums);
      await Async("download verifies expected bytes and hash", ValidDownload);
      await Async("download rejects altered checksum", BadHashDownload);
      await Async("download rejects truncated and oversized bodies", InvalidSizeDownloads);
      await Async("download rejects non-GitHub redirects", ForeignRedirect);
      await Async("download accepts GitHub CDN redirects", GitHubRedirect);
      await Async("download bounds streamed bodies without Content-Length", StreamedSizeLimits);
      await Async("latest-release checks and cancellation", LatestReleaseCheck);
      Sync("extract accepts complete package", ValidExtraction);
      Sync("extract requires all required package files", MissingRequiredFile);
      Sync("extract rejects traversal ADS reserved and unknown roots", UnsafeArchivePaths);
      Sync("extract rejects case-insensitive duplicates and symlinks", DuplicateAndLinkEntries);
      Sync("install preserves unrelated files and replaces managed files", InstallManagedFiles);
      Sync("install failure restores previous package", InstallFailureRestores);
      Sync("partial copy failure restores every previous file", PartialCopyFailure);
      Sync("rollback restores previous package", RollbackRestores);
      Sync("speech stream provides live length and position to System.Speech", SpeechStreamContract);
      await Async("speech reads fill across phone packets until end of input", SpeechPacketReads);
      await Async("stopping speech releases a blocked reader", SpeechStopReleasesRead);
      Sync("lock and sleep must each resume before control returns", OverlappingPauses);
      Sync("automatic pauses preserve an existing manual pause", ManualPauseSurvives);
      Sync("duplicate and unrelated resume events never enable control", UnmatchedResumes);
      Sync("screen opt-in is saved before enable and revocation precedes storage", DisplayPreferenceOrdering);
      Sync("screen preference storage failures never enable or undo revocation", DisplayPreferenceStorageFailure);
      Sync("failed screen enable restores live and persisted preferences", DisplayPreferenceLiveFailure);
      Sync("display power cannot bypass overlapping lock or sleep", DisplayPowerOverlaps);
      Sync("display power notification validates setting length and state", DisplayPowerNotifications);
      Sync("initial session state reads locked disconnected and invalid data", InitialSessionState);
      Sync("session queries tolerate unavailable Remote Desktop Services safely", SessionQueryFallback);
      Sync("session reconciliation preserves manual and sleep pauses", SessionReconciliation);
      Sync("temporary paste restores an empty clipboard and cleanup is retryable", ClipboardCleanup);
      Sync("app activation waits for the foreground confirmation", ActivationCompletion);
      Sync("app activation has a bounded timeout", ActivationTimeout);
      Sync("cancelled app activation stops waiting and cannot succeed", ActivationCancellation);
      Sync("row header reserves status pill width before wrapping title", HeaderReservesPillWidth);
      Sync("narrow row header stacks wide status pill below title without overflow", NarrowHeaderStacksPill);
      Sync("INetwork COM vtable places GetConnectivity before GetCategory", NetworkInterfaceVtableMatchesWindowsSdk);
      Sync("NetworkCheck reads GetCategory instead of GetConnectivity", NetworkCategoryReadsGetCategoryNotConnectivity);
      Sync("NetworkCheck classifies Public Private Domain and firewall blocks", NetworkProfileDetectionCategories);
      await Async("UpdateController catches InvalidDataException and cleans staging", ControllerReportsInvalidDataAndCleansStaging);
      Sync("UpdateInstaller RunStartup skips modal dialog during --complete-update", CompleteUpdateStartupNeverShowsBlockingModal);
      Sync("UpdateInstaller rolls back when --complete-update exits without success", CompleteUpdateFailureRollsBackAndRestartsPrevious);
      Sync("LinkPolicy gates file, terminal, file-server and VNC links behind PowerShell permission", LinkPolicyGatesShellSchemes);
      Sync("input origin recognizes only WinPalm's event marker", InputOriginMarker);
      Sync("current input origin follows the message extra info", InputOriginCurrent);
      Sync("paired devices may approve only when the owner allows it", InputOriginMayGrant);
      Sync("speech language prefers an exact match then the same language", SpeechLanguageMatches);
      Sync("speech language never substitutes another language for a named locale", SpeechLanguageForeign);
      Sync("speech language without a locale falls back to the Windows or first language", SpeechLanguageDefault);
      Sync("unavailable speech language names the language and the phone keyboard", SpeechLanguageMessage);
      Sync("notification-area launch is not settled before two seconds", WindowlessNotSettledEarly);
      Sync("a launch with a window is never treated as windowless", WindowlessWithWindow);
      Sync("notification-area launch settles after two seconds while running", WindowlessSettles);
      Sync("a launch that is not running never settles", WindowlessNotRunning);
      Sync("ClampOverlayOrigin keeps stacked approval prompts inside small screens", OverlayOriginClampsInsideWorkingArea);
      Sync("InputOriginPolicy blocks synthetic approvals unless paired devices may approve", InputOriginPolicyChecks);
      Sync("indirect approval clicks retain the last input origin until a local click", () =>
      {
        var original = InputOrigin.CurrentExtraInfo;
        try
        {
          InputOrigin.CurrentExtraInfo = () => (nint)InputOrigin.Marker;
          InputOrigin.Observe(0x0100);
          InputOrigin.CurrentExtraInfo = () => 0;
          InputOrigin.Observe(0x0102);
          InputOrigin.Observe(0x0200);
          False(InputOrigin.MayGrant(false));
          InputOrigin.Observe(0x0201);
          True(InputOrigin.MayGrant(false));
        }
        finally { InputOrigin.CurrentExtraInfo = original; }
      });
      Sync("WindowLayout centers, finds largest overlap, and clamps across monitors", WindowLayoutGeometry);
    }
    finally { try { Directory.Delete(root, true); } catch { } }
    Console.WriteLine($"{passed} passed, {failed} failed");
    if (failed != 0) Environment.ExitCode = 1;
  }

  private void InputOriginMarker()
  {
    Equal(0x5750_4C4DL, InputOrigin.Marker);
    True(InputOrigin.IsFromWinPalm((nint)0x5750_4C4D));
    False(InputOrigin.IsFromWinPalm(0));
    // Windows marks touch and pen input with a signature of its own.
    False(InputOrigin.IsFromWinPalm(unchecked((nint)0xFF515700)));
  }

  private void InputOriginCurrent()
  {
    var original = InputOrigin.CurrentExtraInfo;
    try
    {
      InputOrigin.CurrentExtraInfo = () => (nint)InputOrigin.Marker;
      True(InputOrigin.CurrentIsFromWinPalm);
      InputOrigin.CurrentExtraInfo = () => 0;
      False(InputOrigin.CurrentIsFromWinPalm);
    }
    finally { InputOrigin.CurrentExtraInfo = original; }
  }

  private void InputOriginMayGrant()
  {
    var original = InputOrigin.CurrentExtraInfo;
    try
    {
      InputOrigin.CurrentExtraInfo = () => (nint)InputOrigin.Marker;
      False(InputOrigin.MayGrant(false));
      True(InputOrigin.MayGrant(true));
      InputOrigin.CurrentExtraInfo = () => 0;
      True(InputOrigin.MayGrant(false));
      True(InputOrigin.MayGrant(true));
    }
    finally { InputOrigin.CurrentExtraInfo = original; }
  }

  private static readonly CultureInfo[] Installed = [CultureInfo.GetCultureInfo("en-US"), CultureInfo.GetCultureInfo("en-GB"), CultureInfo.GetCultureInfo("de-DE")];

  private void SpeechLanguageMatches()
  {
    Equal("en-GB", SpeechLanguage.Match(Installed, "en-gb")?.Name);
    Equal("de-DE", SpeechLanguage.Match(Installed, "de-AT")?.Name);
    Equal("en-US", SpeechLanguage.Match(Installed, "en-AU")?.Name);
    Equal("de-DE", SpeechLanguage.Match(Installed, "de")?.Name);
  }

  private void SpeechLanguageForeign()
  {
    True(SpeechLanguage.Match(Installed, "fr-FR") is null);
    True(SpeechLanguage.Match(Installed, "not a locale") is null);
    True(SpeechLanguage.Match([], "en-US") is null);
  }

  private void SpeechLanguageDefault()
  {
    foreach (var locale in new string?[] { null, "", "  " })
    {
      var match = SpeechLanguage.Match(Installed, locale);
      True(match is not null);
      Equal((Installed.FirstOrDefault(culture => culture.Equals(CultureInfo.CurrentUICulture)) ?? Installed[0]).Name, match!.Name);
    }
    True(SpeechLanguage.Match([], null) is null);
  }

  private void SpeechLanguageMessage()
  {
    var french = SpeechLanguage.Unavailable("fr-FR");
    True(french.Contains(CultureInfo.GetCultureInfo("fr-FR").DisplayName));
    True(french.Contains("phone’s keyboard"));
    var invalid = SpeechLanguage.Unavailable("not a locale");
    True(invalid.Contains("not a locale"));
    True(invalid.Contains("phone’s keyboard"));
  }

  private void OverlappingPauses()
  {
    foreach (var first in new[] { ControlPauseReason.SessionLocked, ControlPauseReason.Sleep, ControlPauseReason.SessionDisconnected })
    foreach (var second in new[] { ControlPauseReason.SessionLocked, ControlPauseReason.Sleep, ControlPauseReason.SessionDisconnected }.Where(value => value != first))
    {
      var state = new ControlPauseState();
      True(state.Suspend(first, false)); True(state.Suspend(second, true));
      True(state.Resume(second) is null); True(state.Active);
      Equal(false, state.Resume(first)); False(state.Active);
    }
  }

  private void InitialSessionState()
  {
    var buffer = System.Runtime.InteropServices.Marshal.AllocHGlobal(20);
    try
    {
      System.Runtime.InteropServices.Marshal.WriteInt32(buffer, 0, 1);
      System.Runtime.InteropServices.Marshal.WriteInt32(buffer, 12, 0);
      System.Runtime.InteropServices.Marshal.WriteInt32(buffer, 16, 0);
      Equal(ControlPauseReason.SessionLocked, SessionAvailability.Parse(buffer, 20));
      System.Runtime.InteropServices.Marshal.WriteInt32(buffer, 16, 1);
      Equal((ControlPauseReason)0, SessionAvailability.Parse(buffer, 20));
      System.Runtime.InteropServices.Marshal.WriteInt32(buffer, 12, 4);
      Equal(ControlPauseReason.SessionDisconnected, SessionAvailability.Parse(buffer, 20));
      System.Runtime.InteropServices.Marshal.WriteInt32(buffer, 16, -1);
      Equal(ControlPauseReason.SessionLocked | ControlPauseReason.SessionDisconnected, SessionAvailability.Parse(buffer, 20));
      Equal(ControlPauseReason.SessionLocked, SessionAvailability.Parse(buffer, 19));
      System.Runtime.InteropServices.Marshal.WriteInt32(buffer, 0, 2);
      Equal(ControlPauseReason.SessionLocked, SessionAvailability.Parse(buffer, 20));
      Equal(ControlPauseReason.SessionLocked, SessionAvailability.Parse(0, 20));
    }
    finally { System.Runtime.InteropServices.Marshal.FreeHGlobal(buffer); }
  }

  private void ClipboardCleanup()
  {
    var ownership = new ClipboardRestore();
    string? original = null;
    string? clipboard = "temporary private text";
    var restored = 0;
    void Restore() { clipboard = original; restored++; }
    ownership.Begin(10);
    ownership.End(10, Restore);
    True(clipboard is null); Equal(1, restored);
    ownership.End(10, Restore); Equal(1, restored);
    original = "old text"; clipboard = "person copied something new";
    ownership.Begin(20);
    ownership.End(21, Restore);
    Equal("person copied something new", clipboard); Equal(1, restored);
    ownership.Begin(30);
    Throws<IOException>(() => ownership.End(30, () => throw new IOException("clipboard busy")));
    ownership.End(30, Restore);
    Equal("old text", clipboard); Equal(2, restored);
  }

  private void SessionQueryFallback()
  {
    var fallbackCalls = 0;
    bool Interactive() { fallbackCalls++; return true; }
    Equal((ControlPauseReason)0, SessionAvailability.Read(() => null, Interactive));
    Equal(1, fallbackCalls);
    Equal(ControlPauseReason.SessionLocked, SessionAvailability.Read(() => null, () => false));
    foreach (var known in new[] { (ControlPauseReason)0, ControlPauseReason.SessionLocked, ControlPauseReason.SessionDisconnected })
      Equal(known, SessionAvailability.Read(() => known, () => throw new InvalidOperationException("known state must win")));
    True(SessionAvailability.IsInteractiveDesktop("Default", true));
    False(SessionAvailability.IsInteractiveDesktop("Default", false));
    False(SessionAvailability.IsInteractiveDesktop("Winlogon", true));
    False(SessionAvailability.IsInteractiveDesktop(null, true));
    var state = new ControlPauseState();
    Equal(true, state.ReconcileSession(SessionAvailability.Read(() => null, () => false), false));
    Equal(false, state.ReconcileSession(SessionAvailability.Read(() => null, Interactive), true));
    False(state.Active);
  }

  private void SessionReconciliation()
  {
    foreach (var manual in new[] { false, true })
    {
      var state = new ControlPauseState();
      Equal(true, state.ReconcileSession(ControlPauseReason.SessionLocked, manual));
      True(state.ReconcileSession(ControlPauseReason.SessionLocked, true) is null);
      Equal(true, state.ReconcileSession(ControlPauseReason.SessionDisconnected, true));
      True(state.Active); False(state.CanView);
      state.Suspend(ControlPauseReason.Sleep, true);
      True(state.ReconcileSession(0, true) is null);
      True(state.Active); False(state.CanView);
      Equal(manual, state.Resume(ControlPauseReason.Sleep));
      False(state.Active);
      True(state.ReconcileSession(0, manual) is null);
    }
  }

  private void ManualPauseSurvives()
  {
    var state = new ControlPauseState();
    True(state.Suspend(ControlPauseReason.Sleep, true));
    True(state.Suspend(ControlPauseReason.SessionLocked, true));
    True(state.Resume(ControlPauseReason.Sleep) is null);
    Equal(true, state.Resume(ControlPauseReason.SessionLocked));
  }

  private void UnmatchedResumes()
  {
    var state = new ControlPauseState();
    True(state.Resume(ControlPauseReason.Sleep) is null);
    True(state.Suspend(ControlPauseReason.SessionLocked, false));
    False(state.Suspend(ControlPauseReason.SessionLocked, true));
    True(state.Resume(ControlPauseReason.Sleep) is null); True(state.Active);
    Equal(false, state.Resume(ControlPauseReason.SessionLocked));
    True(state.Resume(ControlPauseReason.SessionLocked) is null);
  }

  private void DisplayPreferenceOrdering()
  {
    foreach (var enabled in new[] { true, false })
    {
      var preference = !enabled;
      var live = !enabled;
      var calls = new List<string>();
      DisplayPreference.Apply(enabled, preference,
        value => preference = value,
        () => calls.Add($"saved:{preference}"),
        () => { live = preference; calls.Add($"live:{live}"); },
        error => throw new InvalidOperationException("Unexpected rollback", error));
      Equal(enabled, preference); Equal(enabled, live);
      Equal(enabled ? "saved:True,live:True" : "live:False,saved:False", string.Join(',', calls));
    }
  }

  private void DisplayPreferenceStorageFailure()
  {
    foreach (var enabled in new[] { true, false })
    {
      var preference = !enabled;
      var live = !enabled;
      var reported = new List<Exception>();
      Throws<IOException>(() => DisplayPreference.Apply(enabled, preference,
        value => preference = value,
        () => throw new IOException("Simulated unwritable settings"),
        () => live = preference,
        reported.Add));
      False(preference); False(live);
      Equal(enabled ? 1 : 0, reported.Count);
    }
  }

  private void DisplayPreferenceLiveFailure()
  {
    var preference = false;
    var stored = false;
    var live = false;
    Throws<InvalidOperationException>(() => DisplayPreference.Apply(true, preference,
      value => preference = value,
      () => stored = preference,
      () => { if (preference) throw new InvalidOperationException("Simulated core failure"); live = preference; },
      error => throw new Exception("Unexpected rollback failure", error)));
    False(preference); False(stored); False(live);
  }

  private void DisplayPowerOverlaps()
  {
    var state = new ControlPauseState();
    state.DisplayAwake = false;
    False(state.Active); False(state.CanView);
    True(state.Suspend(ControlPauseReason.SessionLocked, false));
    state.DisplayAwake = true;
    False(state.CanView);
    True(state.Suspend(ControlPauseReason.Sleep, true));
    state.DisplayAwake = false;
    True(state.Resume(ControlPauseReason.Sleep) is null); False(state.CanView);
    Equal(false, state.Resume(ControlPauseReason.SessionLocked));
    False(state.Active); False(state.CanView);
    state.DisplayAwake = true;
    True(state.CanView);
  }

  private void DisplayPowerNotifications()
  {
    var pointer = Marshal.AllocHGlobal(24);
    try
    {
      Equal(20, Marshal.SizeOf<DisplayPower.Header>());
      Marshal.StructureToPtr(new DisplayPower.Header { Setting = DisplayPower.Setting, DataLength = 4 }, pointer, false);
      foreach (var value in new[] { 0, 1, 2, 3 })
      {
        Marshal.WriteInt32(pointer, 20, value);
        Equal(value == 0 ? false : value is 1 or 2 ? true : (bool?)null, DisplayPower.Read(pointer));
      }
      Marshal.StructureToPtr(new DisplayPower.Header { Setting = DisplayPower.Setting, DataLength = 1 }, pointer, false);
      True(DisplayPower.Read(pointer) is null);
      Marshal.StructureToPtr(new DisplayPower.Header { Setting = Guid.Empty, DataLength = 4 }, pointer, false);
      True(DisplayPower.Read(pointer) is null);
      True(DisplayPower.Read(0) is null);
    }
    finally { Marshal.FreeHGlobal(pointer); }
  }

  private void ActivationCompletion()
  {
    var calls = 0;
    True(ActivationWait.Run(() => ++calls == 3, () => false, TimeSpan.FromSeconds(1)));
    Equal(3, calls);
  }

  private void ActivationTimeout()
  {
    var watch = System.Diagnostics.Stopwatch.StartNew();
    False(ActivationWait.Run(() => false, () => false, TimeSpan.FromMilliseconds(30)));
    True(watch.Elapsed < TimeSpan.FromSeconds(1));
  }

  private void WindowlessNotSettledEarly()
  {
    var asked = false;
    False(ActivationWait.WindowlessLaunchSettled(TimeSpan.FromMilliseconds(1999), false, () => { asked = true; return true; }));
    False(asked);
  }

  private void WindowlessWithWindow()
  {
    var asked = false;
    False(ActivationWait.WindowlessLaunchSettled(TimeSpan.FromSeconds(10), true, () => { asked = true; return true; }));
    False(asked);
  }

  private void WindowlessSettles()
  {
    True(ActivationWait.WindowlessLaunchSettled(ActivationWait.WindowlessSettle, false, () => true));
    True(ActivationWait.WindowlessLaunchSettled(TimeSpan.FromSeconds(4), false, () => true));
  }

  private void WindowlessNotRunning()
  {
    False(ActivationWait.WindowlessLaunchSettled(TimeSpan.FromSeconds(4), false, () => false));
  }

  private void ActivationCancellation()
  {
    var calls = 0;
    False(ActivationWait.Run(() => { calls++; return true; }, () => true));
    Equal(0, calls);
    False(ActivationWait.Run(() => { calls++; return false; }, () => calls != 0));
    Equal(1, calls);
    var cancelled = false;
    False(ActivationWait.Run(() => { cancelled = true; return true; }, () => cancelled));
  }

  private void ReleaseSelection()
  {
    foreach (var architecture in new[] { "x64", "arm64" })
    {
      var release = Parse(ReleaseJson("v2.3.4", architecture), architecture: architecture);
      Equal(new Version(2, 3, 4), release?.Version);
      Equal($"WinPalm-2.3.4-win-{architecture}.zip", release?.Package?.Name);
      Equal($"WinPalm-2.3.4-win-{architecture}.zip.sha256", release?.Checksum?.Name);
      True(release?.Package?.Url.AbsolutePath.EndsWith("/" + release.Package.Name, StringComparison.Ordinal) == true);
    }
    Throws<InvalidDataException>(() => Parse(ReleaseJson("v2.3.4", "x86"), architecture: "x86"));
  }

  private void SpeechStreamContract()
  {
    using var stream = new PcmAudioStream();
    Equal(long.MaxValue, stream.Length); Equal(0L, stream.Position);
    Equal(0L, stream.Seek(0, SeekOrigin.Current));
    Equal(0L, stream.Seek(0, SeekOrigin.Begin));
    False(stream.CanSeek);
    False(stream.Append([1])); // 16-bit samples must be complete.
    True(stream.Append([1, 2, 3, 4])); stream.Complete();
    var bytes = new byte[4]; Equal(4, stream.Read(bytes, 0, bytes.Length));
    Sequence([1, 2, 3, 4], bytes); Equal(4L, stream.Position);
    Equal(4L, stream.Seek(0, SeekOrigin.Current));
    Throws<NotSupportedException>(() => stream.Seek(0, SeekOrigin.Begin));
    Equal(0, stream.Read(bytes, 0, bytes.Length)); False(stream.Append([5, 6]));
    Parallel.For(0, 8, _ => stream.Complete()); // Repeated cancellation is harmless.
  }

  private async Task SpeechPacketReads()
  {
    using var stream = new PcmAudioStream();
    var bytes = new byte[8];
    var reading = Task.Run(() => stream.Read(bytes, 0, bytes.Length));
    True(stream.Append([1, 2, 3, 4]));
    await Task.Delay(30); False(reading.IsCompleted); // No false EOF at the packet boundary.
    True(stream.Append([5, 6, 7, 8]));
    Equal(8, await reading.WaitAsync(TimeSpan.FromSeconds(2)));
    Sequence([1, 2, 3, 4, 5, 6, 7, 8], bytes); Equal(8L, stream.Position);
    True(stream.Append([9, 10])); stream.Complete();
    Equal(2, stream.Read(bytes, 0, bytes.Length)); Equal(10L, stream.Position);
  }

  private async Task SpeechStopReleasesRead()
  {
    using var stream = new PcmAudioStream();
    var reading = Task.Run(() => stream.Read(new byte[4096], 0, 4096));
    stream.Complete();
    Equal(0, await reading.WaitAsync(TimeSpan.FromSeconds(2)));
  }

  private void InvalidReleases()
  {
    True(Parse(ReleaseJson("v2.3.4", "x64", draft: true)) is null);
    True(Parse(ReleaseJson("v2.3.4", "x64", prerelease: true)) is null);
    True(Parse(ReleaseJson("v1.0.0", "x64"), new Version(1, 0, 0)) is null);
    foreach (var tag in new[] { "v1.2", "v1.2.3-rc.1", "v01.2.3", "v1.2.3/evil", "latest", "v1.2.3.4" })
      True(Parse(ReleaseJson(tag, "x64")) is null, $"accepted malformed tag {tag}");
  }

  private async Task InvalidAssetUrls()
  {
    var missing = Parse(ReleaseJson("v2.3.4", "x64", omitPackage: true));
    True(missing is not null && missing.Package is null);
    foreach (var url in new[] { "http://github.com/rahatsagor/WinPalm/releases/download/v2.3.4/WinPalm-2.3.4-win-x64.zip", "https://evil.example/file", "https://user@github.com/rahatsagor/WinPalm/releases/download/v2.3.4/WinPalm-2.3.4-win-x64.zip", "https://github.com/other/WinPalm/releases/download/v2.3.4/WinPalm-2.3.4-win-x64.zip" })
    {
      var release = Parse(ReleaseJson("v2.3.4", "x64", packageUrl: url));
      True(release?.Package is null, $"accepted {url}");
    }
    var handler = new FakeHandler((_, _) => throw new Exception("foreign package must not be requested"));
    using var updates = new ReleaseUpdates(handler);
    var good = ManualRelease(Encoding.UTF8.GetBytes("abc"));
    var foreignPackage = good with { Package = good.Package! with { Url = new Uri("https://evil.example/file") } };
    var foreignChecksum = good with { Checksum = good.Checksum! with { Url = new Uri("https://evil.example/file") } };
    var missingPackage = good with { Package = null };
    var missingChecksum = good with { Checksum = null };
    foreach (var invalid in new[] { foreignPackage, foreignChecksum })
      await ThrowsAsync<InvalidDataException>(() => updates.DownloadAsync(invalid, root, null, default));
    foreach (var invalid in new[] { missingPackage, missingChecksum })
      await ThrowsAsync<InvalidOperationException>(() => updates.DownloadAsync(invalid, root, null, default));
    Equal(0, handler.Requests.Count);
  }

  private void Checksums()
  {
    var filename = "WinPalm-2.3.4-win-x64.zip";
    var hash = new string('a', 64);
    Equal(hash, ReleaseUpdates.ParseChecksum(hash + "  " + filename + "\n", filename));
    Equal(hash.ToUpperInvariant(), ReleaseUpdates.ParseChecksum(hash.ToUpperInvariant() + " *" + filename, filename));
    foreach (var value in new[] { hash + "  other.zip", hash[..63] + "  " + filename, new string('g', 64) + "  " + filename, hash + "  " + filename + "\n" + hash + "  " + filename, hash + "  ../" + filename })
      Throws<InvalidDataException>(() => ReleaseUpdates.ParseChecksum(value, filename));
  }

  private async Task ValidDownload()
  {
    var bytes = Encoding.UTF8.GetBytes("verified package bytes");
    var release = ManualRelease(bytes);
    var handler = AssetHandler(release, bytes, HashLine(bytes, release.Package!.Name));
    using var updates = new ReleaseUpdates(handler);
    var file = await updates.DownloadAsync(release, Path.Combine(root, "download-valid"), null, default);
    Sequence(bytes, await File.ReadAllBytesAsync(file));
    Equal(2, handler.Requests.Count);
  }

  private async Task BadHashDownload()
  {
    var bytes = Encoding.UTF8.GetBytes("package");
    var release = ManualRelease(bytes);
    var handler = AssetHandler(release, bytes, new string('0', 64) + "  " + release.Package!.Name);
    using var updates = new ReleaseUpdates(handler);
    var dir = Path.Combine(root, "download-hash");
    await ThrowsAsync<InvalidDataException>(() => updates.DownloadAsync(release, dir, null, default));
    False(File.Exists(Path.Combine(dir, "package.zip")));
  }

  private async Task InvalidSizeDownloads()
  {
    var bytes = Encoding.UTF8.GetBytes("right size");
    var release = ManualRelease(bytes);
    var truncated = AssetHandler(release, bytes[..^1], HashLine(bytes, release.Package!.Name));
    using (var updates = new ReleaseUpdates(truncated))
      await ThrowsAsync<InvalidDataException>(() => updates.DownloadAsync(release, Path.Combine(root, "download-short"), null, default));
    var oversized = AssetHandler(release, [.. bytes, 1], HashLine(bytes, release.Package!.Name));
    using (var updates = new ReleaseUpdates(oversized))
      await ThrowsAsync<InvalidDataException>(() => updates.DownloadAsync(release, Path.Combine(root, "download-long"), null, default));
  }

  private async Task ForeignRedirect()
  {
    var bytes = Encoding.UTF8.GetBytes("package");
    var release = ManualRelease(bytes);
    var handler = new FakeHandler((request, _) => request.RequestUri == release.Checksum!.Url
      ? new(HttpStatusCode.OK) { Content = new StringContent(HashLine(bytes, release.Package!.Name)) }
      : new(HttpStatusCode.Redirect) { Headers = { Location = new Uri("https://evil.example/file") } });
    using var updates = new ReleaseUpdates(handler);
    await ThrowsAsync<InvalidDataException>(() => updates.DownloadAsync(release, Path.Combine(root, "download-redirect"), null, default));
    Equal(2, handler.Requests.Count);
  }

  private async Task GitHubRedirect()
  {
    var bytes = Encoding.UTF8.GetBytes("package"); var release = ManualRelease(bytes);
    var cdn = new Uri("https://release-assets.githubusercontent.com/github-production-release-asset/package?token=test");
    var handler = new FakeHandler((request, _) => request.RequestUri == release.Checksum!.Url
      ? new(HttpStatusCode.OK) { Content = new StringContent(HashLine(bytes, release.Package!.Name)) }
      : request.RequestUri == cdn ? new(HttpStatusCode.OK) { Content = new ByteArrayContent(bytes) }
      : new(HttpStatusCode.Redirect) { Headers = { Location = cdn } });
    using var updates = new ReleaseUpdates(handler);
    var file = await updates.DownloadAsync(release, Path.Combine(root, "cdn"), null, default);
    Sequence(bytes, File.ReadAllBytes(file)); Equal(3, handler.Requests.Count);
    False(ReleaseUpdates.AllowedDownloadHost(new Uri("https://release-assets.githubusercontent.com.evil.example/file")));
    False(ReleaseUpdates.AllowedDownloadHost(new Uri("http://objects.githubusercontent.com/file")));
  }

  private async Task StreamedSizeLimits()
  {
    var bytes = Encoding.UTF8.GetBytes("package"); var release = ManualRelease(bytes);
    foreach (var actual in new[] { bytes[..^1], new byte[65536] })
    {
      var handler = new FakeHandler((request, _) => request.RequestUri == release.Checksum!.Url
        ? new(HttpStatusCode.OK) { Content = new StringContent(HashLine(bytes, release.Package!.Name)) }
        : new(HttpStatusCode.OK) { Content = new StreamContent(new UnseekableStream(actual)) });
      using var updates = new ReleaseUpdates(handler);
      var dir = Path.Combine(root, "stream-" + actual.Length);
      await ThrowsAsync<InvalidDataException>(() => updates.DownloadAsync(release, dir, null, default));
      False(File.Exists(Path.Combine(dir, "package.zip")));
    }
  }

  private async Task LatestReleaseCheck()
  {
    var handler = new FakeHandler((_, _) => new(HttpStatusCode.OK) { Content = new StringContent(ReleaseJson("v2.3.4", "x64")) });
    using (var updates = new ReleaseUpdates(handler))
      Equal(new Version(2, 3, 4), (await updates.CheckAsync(new Version(1, 0, 0), "x64", default))?.Version);
    Equal("https://api.github.com/repos/rahatsagor/WinPalm/releases/latest", handler.Requests.Single()?.AbsoluteUri);
    using (var updates = new ReleaseUpdates(new FakeHandler((_, _) => new(HttpStatusCode.NotFound))))
      True(await updates.CheckAsync(new Version(1, 0, 0), "x64", default) is null);
    using var cancelled = new CancellationTokenSource(); cancelled.Cancel();
    using var service = new ReleaseUpdates(new FakeHandler((_, token) => { token.ThrowIfCancellationRequested(); return new(HttpStatusCode.OK); }));
    await ThrowsAsync<OperationCanceledException>(() => service.CheckAsync(new Version(1, 0, 0), "x64", cancelled.Token));
  }

  private void ValidExtraction()
  {
    var archive = MakeZip("extract-valid", RequiredEntries());
    var destination = Path.Combine(root, "extracted-valid");
    UpdatePackage.Extract(archive, destination);
    True(File.Exists(Path.Combine(destination, "WinPalm.exe")));
    True(File.Exists(Path.Combine(destination, "web", "index.html")));
  }

  private void MissingRequiredFile()
  {
    foreach (var missing in RequiredEntries())
    {
      var entries = RequiredEntries().Where(e => e.Name != missing.Name).ToArray();
      var archive = MakeZip("extract-missing-" + Guid.NewGuid().ToString("N"), entries);
      var destination = Path.Combine(root, "extracted-missing-" + Guid.NewGuid().ToString("N"));
      Throws<InvalidDataException>(() => UpdatePackage.Extract(archive, destination));
      False(Directory.Exists(destination));
    }
  }

  private void UnsafeArchivePaths()
  {
    foreach (var path in new[] { "../escape", "web/../../escape", "web/file:stream", "web/CON.txt", "unowned.txt", "other/file" })
    {
      var archive = MakeZip("unsafe-" + Guid.NewGuid().ToString("N"), [.. RequiredEntries(), new ZipEntryData(path, "x")]);
      Throws<InvalidDataException>(() => UpdatePackage.Extract(archive, Path.Combine(root, "unsafe-out-" + Guid.NewGuid().ToString("N"))), path);
    }
  }

  private void DuplicateAndLinkEntries()
  {
    var duplicate = MakeZip("duplicate", [.. RequiredEntries(), new ZipEntryData("web/index.html", "duplicate")]);
    Throws<InvalidDataException>(() => UpdatePackage.Extract(duplicate, Path.Combine(root, "duplicate-out")));
    var caseDuplicate = MakeZip("case-duplicate", [.. RequiredEntries(), new ZipEntryData("web/INDEX.HTML", "duplicate")]);
    Throws<InvalidDataException>(() => UpdatePackage.Extract(caseDuplicate, Path.Combine(root, "case-duplicate-out")));
    var linked = MakeZip("link", [.. RequiredEntries(), new ZipEntryData("web/link", "target", 0xA000)]);
    Throws<InvalidDataException>(() => UpdatePackage.Extract(linked, Path.Combine(root, "link-out")));
  }

  private void InstallManagedFiles()
  {
    var (target, payload, backup) = InstallFixture("install-managed");
    File.WriteAllText(Path.Combine(target, "user-data.txt"), "keep");
    File.WriteAllText(Path.Combine(target, "web", "old.js"), "stale");
    UpdatePackage.Install(payload, target, backup);
    Equal("new app", File.ReadAllText(Path.Combine(target, "WinPalm.exe")));
    Equal("new web", File.ReadAllText(Path.Combine(target, "web", "index.html")));
    False(File.Exists(Path.Combine(target, "web", "old.js")));
    Equal("keep", File.ReadAllText(Path.Combine(target, "user-data.txt")));
    True(File.Exists(Path.Combine(backup, "WinPalm.exe")));
  }

  private void InstallFailureRestores()
  {
    var (target, payload, backup) = InstallFixture("install-failure");
    File.WriteAllText(Path.Combine(target, "unrelated.txt"), "untouched");
    var thrown = false;
    try { UpdatePackage.Install(payload, target, backup, (_, _) => { if (!thrown) { thrown = true; throw new IOException("injected"); } }); }
    catch (IOException) { }
    True(thrown);
    Equal("old app", File.ReadAllText(Path.Combine(target, "WinPalm.exe")));
    Equal("old web", File.ReadAllText(Path.Combine(target, "web", "index.html")));
    Equal("old stale", File.ReadAllText(Path.Combine(target, "web", "old.js")));
    Equal("untouched", File.ReadAllText(Path.Combine(target, "unrelated.txt")));
    False(Directory.Exists(backup));
  }

  private void RollbackRestores()
  {
    var (target, payload, backup) = InstallFixture("rollback");
    UpdatePackage.Install(payload, target, backup);
    UpdatePackage.RollBack(target, backup);
    Equal("old app", File.ReadAllText(Path.Combine(target, "WinPalm.exe")));
    Equal("old web", File.ReadAllText(Path.Combine(target, "web", "index.html")));
    Equal("old stale", File.ReadAllText(Path.Combine(target, "web", "old.js")));
    False(Directory.Exists(backup));
  }

  private void PartialCopyFailure()
  {
    var (target, payload, backup) = InstallFixture("partial-copy");
    var copies = 0;
    Throws<IOException>(() => UpdatePackage.Install(payload, target, backup, (from, to) =>
    {
      if (++copies == 2) { File.WriteAllText(to, "partial new file"); throw new IOException("Disk full during copy"); }
      File.Copy(from, to);
    }));
    Equal(2, copies);
    Equal("old app", File.ReadAllText(Path.Combine(target, "WinPalm.exe")));
    Equal("old web", File.ReadAllText(Path.Combine(target, "web", "index.html")));
    Equal("old stale", File.ReadAllText(Path.Combine(target, "web", "old.js")));
    False(Directory.Exists(backup));
  }

  private (string Target, string Payload, string Backup) InstallFixture(string name)
  {
    var target = Path.Combine(root, name, "target"); var payload = Path.Combine(root, name, "payload"); var backup = Path.Combine(root, name, "backup");
    Directory.CreateDirectory(Path.Combine(target, "web")); Directory.CreateDirectory(Path.Combine(payload, "web"));
    File.WriteAllText(Path.Combine(target, "WinPalm.exe"), "old app");
    File.WriteAllText(Path.Combine(target, "web", "index.html"), "old web");
    File.WriteAllText(Path.Combine(target, "web", "old.js"), "old stale");
    File.WriteAllText(Path.Combine(payload, "WinPalm.exe"), "new app");
    File.WriteAllText(Path.Combine(payload, "web", "index.html"), "new web");
    return (target, payload, backup);
  }

  private string MakeZip(string name, IEnumerable<ZipEntryData> entries)
  {
    var file = Path.Combine(root, name + ".zip");
    using var zip = ZipFile.Open(file, ZipArchiveMode.Create);
    foreach (var item in entries)
    {
      var entry = zip.CreateEntry(item.Name, CompressionLevel.NoCompression);
      if (item.ExternalAttributes != 0) entry.ExternalAttributes = item.ExternalAttributes << 16;
      using var writer = new StreamWriter(entry.Open()); writer.Write(item.Content);
    }
    return file;
  }

  private static ZipEntryData[] RequiredEntries() => [
    new("WinPalm.exe", "app"), new("winpalm_core.dll", "core"), new("web/index.html", "index"),
    new("web/source.zip", "source"), new("web/LICENSE.txt", "license"), new("Resources/WinPalm.ico", "icon"), new("LICENSE", "license"), new("NOTICE", "notice"), new("THIRD_PARTY_NOTICES.md", "notices")];

  private static ReleaseUpdates.Release? Parse(string json, Version? current = null, string architecture = "x64")
  {
    using var doc = JsonDocument.Parse(json);
    return ReleaseUpdates.Parse(doc.RootElement, current ?? new Version(1, 0, 0), architecture);
  }

  private static string ReleaseJson(string tag, string architecture, bool draft = false, bool prerelease = false, bool omitPackage = false, string? packageUrl = null, long packageSize = 10)
  {
    var version = tag.TrimStart('v'); var package = $"WinPalm-{version}-win-{architecture}.zip";
    var assets = new List<object>();
    if (!omitPackage) assets.Add(new { name = package, size = packageSize, browser_download_url = packageUrl ?? AssetUri(tag, package) });
    assets.Add(new { name = package + ".sha256", size = 100, browser_download_url = AssetUri(tag, package + ".sha256") });
    return JsonSerializer.Serialize(new { draft, prerelease, tag_name = tag, body = "notes", assets });
  }

  private static ReleaseUpdates.Release ManualRelease(byte[] packageBytes)
  {
    const string tag = "v2.3.4"; var name = "WinPalm-2.3.4-win-x64.zip";
    return new(new Version(2, 3, 4), tag, "", new Uri($"https://github.com/{ReleaseUpdates.Repository}/releases/tag/{tag}"), new(name, new Uri(AssetUri(tag, name)), packageBytes.Length), new(name + ".sha256", new Uri(AssetUri(tag, name + ".sha256")), 100));
  }

  private static FakeHandler AssetHandler(ReleaseUpdates.Release release, byte[] package, string checksum) => new((request, _) =>
  {
    if (request.RequestUri == release.Checksum!.Url) return new(HttpStatusCode.OK) { Content = new StringContent(checksum) };
    if (request.RequestUri == release.Package!.Url) return new(HttpStatusCode.OK) { Content = new ByteArrayContent(package) };
    throw new Exception("unexpected URL " + request.RequestUri);
  });

  private static string HashLine(byte[] bytes, string filename) => Convert.ToHexString(SHA256.HashData(bytes)) + "  " + filename;

  private static void HeaderReservesPillWidth()
  {
    // Simulated 320px title wraps to 2 lines when a 90px pill + 8px gap reduces available width from 360px to 262px.
    (int Width, int Height) Measure(int maxW) => maxW >= 320 ? (320, 18) : (maxW, 36);
    var withoutPill = LayoutMath.MeasureHeader(360, 0, 20, 8, 4, 90, Measure);
    var withPill = LayoutMath.MeasureHeader(360, 90, 20, 8, 4, 90, Measure);
    Equal(18, withoutPill.HeaderHeight);
    Equal(262, withPill.TitleMaxWidth);
    False(withPill.PillBelowTitle);
    Equal(36, withPill.HeaderHeight);
  }

  private static void NarrowHeaderStacksPill()
  {
    (int Width, int Height) Measure(int maxW) => (Math.Min(140, maxW), 18);
    var stacked = LayoutMath.MeasureHeader(160, 95, 20, 8, 4, 90, Measure);
    True(stacked.PillBelowTitle);
    Equal(160, stacked.TitleMaxWidth);
    Equal(42, stacked.HeaderHeight);
  }

  private void NetworkInterfaceVtableMatchesWindowsSdk()
  {
    var methods = typeof(NetworkCheck.INetwork).GetMethods().Select(m => m.Name).ToArray();
    string[] expected =
    [
      "GetName", "SetName", "GetDescription", "SetDescription", "GetNetworkId",
      "GetDomainType", "GetNetworkConnections", "GetTimeCreatedAndConnected",
      "IsConnectedToInternet", "IsConnected", "GetConnectivity", "GetCategory", "SetCategory"
    ];
    Equal(expected.Length, methods.Length);
    for (var i = 0; i < expected.Length; i++) Equal(expected[i], methods[i]);
    Equal("GetConnectivity", methods[10]);
    Equal("GetCategory", methods[11]);
  }

  private void NetworkCategoryReadsGetCategoryNotConnectivity()
  {
    var priv = NetworkCheck.ReadNetwork(new FakeNetwork("Home Wi-Fi", connectivity: 0x40, category: NetworkCheck.Private));
    True(priv is { Name: "Home Wi-Fi", Category: NetworkCheck.Private });
    var pub = NetworkCheck.ReadNetwork(new FakeNetwork("Cafe Wi-Fi", connectivity: 0x40, category: NetworkCheck.Public));
    True(pub is { Name: "Cafe Wi-Fi", Category: NetworkCheck.Public });
    True(NetworkCheck.ReadNetwork(new FakeNetwork("Broken", 0x40, NetworkCheck.Private, categoryHr: unchecked((int)0x80004005))) is null);
  }

  private void NetworkProfileDetectionCategories()
  {
    var pub = NetworkCheck.Find([("Cafe Wi-Fi", NetworkCheck.Public)], _ => []);
    True(pub is not null && pub.Target == "ms-settings:network-status" && pub.Message.Contains("Cafe Wi-Fi"));
    True(NetworkCheck.Find([("Home Wi-Fi", NetworkCheck.Private)], _ => []) is null);
    True(NetworkCheck.Find([("Corp Domain", NetworkCheck.Domain)], _ => []) is null);
    True(NetworkCheck.Find([("Cafe Wi-Fi", NetworkCheck.Public), ("Home Wi-Fi", NetworkCheck.Private)], _ => []) is null);
    var blocked = NetworkCheck.Find([("Home Wi-Fi", NetworkCheck.Private)], _ => ["Private"]);
    True(blocked is not null && blocked.Target == "firewall" && blocked.Message.Contains("Private"));
    True(NetworkCheck.Find([], _ => ["Private"]) is null);
  }

  private async Task ControllerReportsInvalidDataAndCleansStaging()
  {
    var previousDataDir = Preferences.DataDirectory;
    var testDataDir = Path.Combine(root, "controller-data");
    Directory.CreateDirectory(testDataDir);
    Preferences.UseTestDirectory(testDataDir);
    try
    {
      var arch = RuntimeInformation.ProcessArchitecture.ToString().ToLowerInvariant();
      var badZipBytes = MakeIncompleteZipBytes();
      var releaseJson = ReleaseJson("v9.9.9", arch, packageSize: badZipBytes.Length);

      var badChecksumHandler = new FakeHandler((request, _) =>
      {
        var uri = request.RequestUri!.AbsoluteUri;
        if (uri.EndsWith("/releases/latest", StringComparison.Ordinal))
          return new(HttpStatusCode.OK) { Content = new StringContent(releaseJson) };
        if (uri.EndsWith(".sha256", StringComparison.Ordinal))
          return new(HttpStatusCode.OK) { Content = new StringContent(new string('0', 64) + $"  WinPalm-9.9.9-win-{arch}.zip") };
        return new(HttpStatusCode.OK) { Content = new ByteArrayContent(badZipBytes) };
      });
      using (var updates = new ReleaseUpdates(badChecksumHandler))
      using (var controller = new UpdateController(new Preferences(), updates))
      {
        var restarted = false;
        controller.RestartRequested += () => restarted = true;
        await controller.CheckAsync();
        True(controller.Available is not null);
        await controller.InstallAsync();
        False(controller.Installing);
        False(controller.Busy);
        False(restarted);
        True(controller.Available is not null);
        True(controller.Message.StartsWith("Couldn’t install the update.", StringComparison.Ordinal), controller.Message);
        True(controller.Message.Contains("checksum", StringComparison.OrdinalIgnoreCase), controller.Message);
        Equal(0, Directory.GetDirectories(UpdateInstaller.StagingRoot).Length);
      }

      var validChecksumForBadZip = Convert.ToHexString(SHA256.HashData(badZipBytes)) + $"  WinPalm-9.9.9-win-{arch}.zip";
      var badArchiveHandler = new FakeHandler((request, _) =>
      {
        var uri = request.RequestUri!.AbsoluteUri;
        if (uri.EndsWith("/releases/latest", StringComparison.Ordinal))
          return new(HttpStatusCode.OK) { Content = new StringContent(releaseJson) };
        if (uri.EndsWith(".sha256", StringComparison.Ordinal))
          return new(HttpStatusCode.OK) { Content = new StringContent(validChecksumForBadZip) };
        return new(HttpStatusCode.OK) { Content = new ByteArrayContent(badZipBytes) };
      });
      using (var updates = new ReleaseUpdates(badArchiveHandler))
      using (var controller = new UpdateController(
        new Preferences(),
        updates,
        (archive, stage, _, _, token) => UpdatePackage.Extract(archive, Path.Combine(stage, "payload"), token)))
      {
        var restarted = false;
        controller.RestartRequested += () => restarted = true;
        await controller.CheckAsync();
        await controller.InstallAsync();
        False(controller.Installing);
        False(restarted);
        True(controller.Message.StartsWith("Couldn’t install the update.", StringComparison.Ordinal), controller.Message);
        True(controller.Message.Contains("incomplete", StringComparison.OrdinalIgnoreCase), controller.Message);
        Equal(0, Directory.GetDirectories(UpdateInstaller.StagingRoot).Length);
      }
    }
    finally { Preferences.UseTestDirectory(previousDataDir); }
  }

  private byte[] MakeIncompleteZipBytes()
  {
    using var memory = new MemoryStream();
    using (var zip = new ZipArchive(memory, ZipArchiveMode.Create, leaveOpen: true))
    {
      var entry = zip.CreateEntry("WinPalm.exe", CompressionLevel.NoCompression);
      using var writer = new StreamWriter(entry.Open());
      writer.Write("not-complete");
    }
    return memory.ToArray();
  }

  private void CompleteUpdateStartupNeverShowsBlockingModal()
  {
    var recorded = 0;
    var modalShown = false;
    Throws<InvalidOperationException>(() => UpdateInstaller.RunStartup(
      () => throw new InvalidOperationException("port unavailable"),
      _ => recorded++,
      _ => modalShown = true,
      completingUpdate: true));
    Equal(1, recorded);
    False(modalShown);

    recorded = 0;
    UpdateInstaller.RunStartup(
      () => throw new InvalidOperationException("port unavailable"),
      _ => recorded++,
      _ => modalShown = true,
      completingUpdate: false);
    Equal(1, recorded);
    True(modalShown);
  }

  private void CompleteUpdateFailureRollsBackAndRestartsPrevious()
  {
    var (target, payload, _) = InstallFixture("verify-rollback");
    var id = Guid.NewGuid().ToString("N");
    var stage = Path.Combine(root, "verify-stage-" + id);
    Directory.CreateDirectory(stage);
    var restoredCalls = 0;

    Throws<IOException>(() => UpdateInstaller.InstallAndVerify(
      id,
      stage,
      payload,
      target,
      StartFailingChildProcess,
      () => restoredCalls++,
      maxPolls: 200,
      pollIntervalMs: 10));

    Equal(1, restoredCalls);
    Equal("old app", File.ReadAllText(Path.Combine(target, "WinPalm.exe")));
    Equal("old web", File.ReadAllText(Path.Combine(target, "web", "index.html")));
    Equal("old stale", File.ReadAllText(Path.Combine(target, "web", "old.js")));
    False(Directory.Exists(Path.Combine(target, ".winpalm-backup-" + id)));
    False(File.Exists(Path.Combine(stage, "finished")));

    var idSuccess = Guid.NewGuid().ToString("N");
    var stageSuccess = Path.Combine(root, "verify-stage-" + idSuccess);
    Directory.CreateDirectory(stageSuccess);
    var restoredOnSuccess = 0;
    var code = UpdateInstaller.InstallAndVerify(
      idSuccess,
      stageSuccess,
      payload,
      target,
      () =>
      {
        var proc = StartFailingChildProcess();
        File.WriteAllText(Path.Combine(stageSuccess, "success"), "success");
        return proc;
      },
      () => restoredOnSuccess++,
      maxPolls: 200,
      pollIntervalMs: 10);

    Equal(0, code);
    Equal(0, restoredOnSuccess);
    Equal("new app", File.ReadAllText(Path.Combine(target, "WinPalm.exe")));
    Equal("new web", File.ReadAllText(Path.Combine(target, "web", "index.html")));
    False(File.Exists(Path.Combine(target, "web", "old.js")));
    False(Directory.Exists(Path.Combine(target, ".winpalm-backup-" + idSuccess)));
    True(File.Exists(Path.Combine(stageSuccess, "finished")));
  }

  private static Process? StartFailingChildProcess()
  {
    var host = Environment.ProcessPath ?? throw new InvalidOperationException("ProcessPath unavailable");
    var info = new ProcessStartInfo(host) { UseShellExecute = false };
    if (Path.GetFileNameWithoutExtension(host).Equals("dotnet", StringComparison.OrdinalIgnoreCase))
      info.ArgumentList.Add(typeof(Tests).Assembly.Location);
    info.ArgumentList.Add("--test-child-fail");
    return Process.Start(info);
  }

  private sealed class FakeNetwork(string name, int connectivity, int category, int categoryHr = 0) : NetworkCheck.INetwork
  {
    public int GetName(out string? n) { n = name; return 0; }
    public int SetName(string n) => 0;
    public int GetDescription(out string? d) { d = ""; return 0; }
    public int SetDescription(string d) => 0;
    public int GetNetworkId(out Guid id) { id = Guid.Empty; return 0; }
    public int GetDomainType(out int type) { type = 0; return 0; }
    public int GetNetworkConnections(out nint connections) { connections = 0; return 0; }
    public int GetTimeCreatedAndConnected(out uint cl, out uint ch, out uint dl, out uint dh) { cl = ch = dl = dh = 0; return 0; }
    public int IsConnectedToInternet(out short connected) { connected = -1; return 0; }
    public int IsConnected(out short connected) { connected = -1; return 0; }
    public int GetConnectivity(out int c) { c = connectivity; return 0; }
    public int GetCategory(out int c) { c = category; return categoryHr; }
    public int SetCategory(int c) => 0;
  }

  private void LinkPolicyGatesShellSchemes()
  {
    True(LinkPolicy.IsAllowed("https://example.com", allowShell: false));
    True(LinkPolicy.IsAllowed(" http://localhost:8790 ", allowShell: false));
    True(LinkPolicy.IsAllowed("mailto:user@example.com", allowShell: false));
    False(LinkPolicy.IsAllowed("javascript:alert(1)", allowShell: true));
    False(LinkPolicy.IsAllowed("data:text/html,hi", allowShell: true));
    False(LinkPolicy.IsAllowed("no-scheme", allowShell: true));
    False(LinkPolicy.IsAllowed("", allowShell: true));
    foreach (var url in new[] { "file:///C:/x.bat", "ssh://host", "sftp://server/file", "ftps://server/file", "dav://server/path", "davs://server/path", "webdav://server/path", "webdavs://server/path", "vnc://pc.local", "ms-msdt:/id/test" })
    {
      False(LinkPolicy.IsAllowed(url, allowShell: false));
      True(LinkPolicy.IsAllowed(url, allowShell: true));
    }
  }

  private void OverlayOriginClampsInsideWorkingArea()
  {
    var normal = LayoutMath.ClampOverlayOrigin(0, 0, 1920, 1080, 392, 220, 20, 0, 18);
    Equal((1508, 840), normal);
    var stacked = LayoutMath.ClampOverlayOrigin(0, 0, 1920, 1080, 392, 220, 20, 3, 18);
    Equal((1454, 786), stacked);
    var tight = LayoutMath.ClampOverlayOrigin(100, 50, 480, 300, 392, 240, 20, 4, 18);
    Equal((120, 70), tight);
  }

  private void InputOriginPolicyChecks()
  {
    True(InputOriginPolicy.IsFromWinPalm((nuint)InputOriginPolicy.DefaultMarker, InputOriginPolicy.DefaultMarker));
    False(InputOriginPolicy.IsFromWinPalm(0, InputOriginPolicy.DefaultMarker));
    False(InputOriginPolicy.IsFromWinPalm(0x1234, InputOriginPolicy.DefaultMarker));
    True(InputOriginPolicy.MayGrant(allowDeviceApprovals: false, currentIsFromWinPalm: false));
    False(InputOriginPolicy.MayGrant(allowDeviceApprovals: false, currentIsFromWinPalm: true));
    True(InputOriginPolicy.MayGrant(allowDeviceApprovals: true, currentIsFromWinPalm: true));
    True(InputOriginPolicy.MayGrant(allowDeviceApprovals: true, currentIsFromWinPalm: false));
    False(InputOriginPolicy.TracksInputMessage(0x0102)); // WM_CHAR
    False(InputOriginPolicy.TracksInputMessage(0x0106)); // WM_SYSCHAR
    False(InputOriginPolicy.TracksInputMessage(0x0200)); // WM_MOUSEMOVE
    True(InputOriginPolicy.TracksInputMessage(0x0100));  // WM_KEYDOWN
    True(InputOriginPolicy.TracksInputMessage(0x0201));  // WM_LBUTTONDOWN
    True(InputOriginPolicy.TracksInputMessage(0x0202));  // WM_LBUTTONUP
    True(InputOriginPolicy.TracksInputMessage(0x0246));  // WM_POINTERDOWN
  }

  private void WindowLayoutGeometry()
  {
    var primary = new WindowLayout.RectI(0, 0, 1920, 1080);
    var leftMonitor = new WindowLayout.RectI(-1920, 0, 0, 1080);
    var usableSmall = new WindowLayout.RectI(-1280, 40, 0, 720);

    Equal((460, 240), WindowLayout.CenteredPosition(1000, 600, primary));
    Equal(0, WindowLayout.CurrentDisplayIndex(new(100, 100, 1100, 700), [primary, leftMonitor]));
    Equal(1, WindowLayout.CurrentDisplayIndex(new(-1200, 100, 200, 700), [primary, leftMonitor]));
    True(WindowLayout.CurrentDisplayIndex(new(5000, 5000, 5400, 5300), [primary, leftMonitor]) is null);

    var moved = WindowLayout.ComputeMoveBounds(new(0, 0, 1600, 900), usableSmall);
    Equal(new WindowLayout.RectI(-1280, 40, 0, 720), moved);
    var smaller = WindowLayout.ComputeMoveBounds(new(0, 0, 800, 400), usableSmall);
    Equal(new WindowLayout.RectI(-1040, 180, -240, 580), smaller);
  }

  private static string AssetUri(string tag, string name) => $"https://github.com/{ReleaseUpdates.Repository}/releases/download/{tag}/{name}";
  private static Uri ChecksumUri(string tag, string name) => new(AssetUri(tag, name));

  private void Sync(string name, Action action)
  {
    try { action(); pass(name); } catch (Exception e) { fail(name, e); }
  }
  private async Task Async(string name, Func<Task> action)
  {
    try { await action(); pass(name); } catch (Exception e) { fail(name, e); }
  }
  private void pass(string name) { passed++; Console.WriteLine("PASS " + name); }
  private void fail(string name, Exception e) { failed++; Console.WriteLine("FAIL " + name + ": " + e.Message); }
  private static void True(bool value, string? message = null) { if (!value) throw new Exception(message ?? "expected true"); }
  private static void False(bool value) => True(!value, "expected false");
  private static void Equal<T>(T expected, T? actual) { if (!EqualityComparer<T>.Default.Equals(expected, actual)) throw new Exception($"expected {expected}, got {actual}"); }
  private static void Sequence(byte[] expected, byte[] actual) { if (!expected.SequenceEqual(actual)) throw new Exception("byte sequence differs"); }
  private static void Throws<T>(Action action, string? context = null) where T : Exception
  {
    try { action(); } catch (T) { return; }
    throw new Exception("expected " + typeof(T).Name + (context is null ? "" : ": " + context));
  }
  private static async Task ThrowsAsync<T>(Func<Task> action) where T : Exception
  {
    try { await action(); } catch (T) { return; }
    throw new Exception("expected " + typeof(T).Name);
  }
  private sealed record ZipEntryData(string Name, string Content, int ExternalAttributes = 0);
}

sealed class UnseekableStream(byte[] bytes) : MemoryStream(bytes)
{
  public override bool CanSeek => false;
}

sealed class FakeHandler(Func<HttpRequestMessage, CancellationToken, HttpResponseMessage> respond) : HttpMessageHandler
{
  internal List<Uri?> Requests { get; } = [];
  protected override Task<HttpResponseMessage> SendAsync(HttpRequestMessage request, CancellationToken cancellationToken)
  {
    Requests.Add(request.RequestUri);
    return Task.FromResult(respond(request, cancellationToken));
  }
}
