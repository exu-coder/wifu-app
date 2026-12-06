# Wifu

Standalone Android APK for the Wifu chat/call UI.

- **UI:** the existing `full.html` WebView UI (voice-reactive glow, rainbow ring, typing dots, call screen)
- **Backend:** Rust local server (`tiny_http`) bound to loopback, started from Android via JNI
- **LLM:** OpenRouter chat completions proxied by the Rust backend (API key/model/reasoning configured in-app via `/key`)
- **Voice:** bundled offline models
  - STT: Whisper tiny (`ggml-tiny-q5_1.bin`)
  - TTS: Piper Amy (`en_US-amy-medium`)
- **Package:** `com.wifu.app`

## Build

The APK is built by GitHub Actions (`.github/workflows/build.yml`).

The workflow:
1. decodes bundled image assets from `assets/*.b64`
2. downloads the Amy/Whisper model files
3. packages `espeak-ng-data` for Piper
4. builds the Rust backend for `aarch64-linux-android`
5. assembles and signs a release APK

The resulting APK is uploaded as a workflow artifact and published to the `latest` prerelease.

## Notes

- The app stores API key/model/reasoning and chat history locally on-device.
- The local backend only listens on `127.0.0.1` and requires a per-launch token.
- The explicit persona prompt is not bundled; the app uses a safe default persona and can be changed with `/prompt`.
