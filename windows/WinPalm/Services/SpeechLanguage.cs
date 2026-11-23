using System.Globalization;
namespace WinPalm.Services;

/// Chooses the installed offline recognizer for a phone's language. A phone
/// that names a language no recognizer covers gets an explanation instead of
/// text recognized in a different language.
internal static class SpeechLanguage
{
  internal static CultureInfo? Match(IReadOnlyList<CultureInfo> installed, string? locale)
  {
    if (string.IsNullOrWhiteSpace(locale))
      return installed.FirstOrDefault(culture => culture.Equals(CultureInfo.CurrentUICulture)) ?? installed.FirstOrDefault();
    locale = locale.Trim();
    var language = locale.Split('-', '_')[0];
    return installed.FirstOrDefault(culture => string.Equals(culture.Name, locale, StringComparison.OrdinalIgnoreCase))
        ?? installed.FirstOrDefault(culture => string.Equals(culture.TwoLetterISOLanguageName, language, StringComparison.OrdinalIgnoreCase));
  }

  internal static string Unavailable(string locale)
  {
    string language;
    try { language = CultureInfo.GetCultureInfo(locale.Trim()).DisplayName; }
    catch (CultureNotFoundException) { language = locale.Trim(); }
    catch (ArgumentException) { language = locale.Trim(); }
    if (language.Length == 0 || language.Length > 64) language = language.Length == 0 ? "this language" : language[..64];
    return $"This PC can’t transcribe {language} offline, and WinPalm doesn’t send speech anywhere else. Install the {language} speech language in Windows Settings → Time & language → Speech (WinPalm → General → Check setup lists what is installed), or use the microphone on your phone’s keyboard.";
  }
}
