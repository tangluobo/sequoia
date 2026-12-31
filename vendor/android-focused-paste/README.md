# Android focused-field paste

On devices with root ADB, Tomato synchronizes the clipboard through scrcpy and invokes this shell UiAutomator test when the user requests paste. The test performs Android's `ACTION_PASTE` on the active editable field. It reports the action outcome and leaves field contents on the device. The desktop deletes the temporary JAR after the operation. If the device lacks the required UiAutomator API or the field lacks the action, Tomato can use the existing paste key.

Rebuild the embedded JAR with `scripts/build-android-focused-paste.ps1`, JDK 21, Android SDK `android.jar`, and D8 8.3.37. The `UiAutomatorTestCase` stub is used by the compiler. Android provides its runtime implementation.
