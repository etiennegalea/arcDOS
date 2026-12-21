# Android client

## Install the web interface with Brave

The web build includes a PWA manifest and regular and maskable launcher icons derived from `apps/web/static/arcdos.svg`. Deploy the web build over HTTPS, open `/files` in Brave on Android, and choose **Add to Home screen** from Brave's menu. Complete the installation prompt. ArcDOS launches in a standalone window using the existing responsive web interface.

The installed web app uses the server's web Keycloak sign-in, session cookies, and CSRF protection. Its scope includes the same-origin authentication callback and file routes. The manifest and icons are public static assets so installation can start before sign-in. File access still requires server authorization. Installation requires a network connection to use ArcDOS, and uploads and downloads use the existing browser transfer queue.

After deploying, verify on an Android device that installation uses the ArcDOS name and icon, launch opens the file manager, Keycloak sign-in returns to ArcDOS, and a synthetic file can be uploaded and downloaded with matching contents. Repeat after closing and reopening the installed app, then sign out and confirm that file access requires sign-in again.

## Native Android client

Android uses browser-based Keycloak sign-in with a public OIDC client, S256 PKCE, and the realm's password and MFA policy. The client includes device unlock, paginated browsing, folder creation, rename, trash, bounded UTF-8 previews, and downloads to the system file picker. File mutations use the server's existing revision preconditions.

Choose **Upload file** to stage one document of up to 64 MiB. The app keeps the staged bytes, checksum, and server upload ID in private storage. After an interruption, unlock and choose **Resume** to continue from the server's committed offset. A destination conflict preserves the existing file and the staged upload. Discard the pending upload before choosing another destination.

**Sync changes** stores a bounded set of recent events and an independent durable cursor per device sign-in. Journal sync is read-only. Background transfer scheduling, camera backup, and bidirectional folder synchronization are later M8 work.

## Configure and build

Register the [Keycloak Android client](deployment/keycloak.md#register-arcdos-clients) in the same realm as the confidential web client. Enable the ArcDOS Keycloak overlay on the server and use the exact realm issuer from discovery in the Android build. Set the Android client ID on both sides. The redirect URI is `io.arcdos.mobile:/oauth2redirect`.

Install JDK 21, Android SDK Platform 37, and Build Tools 36.0.0. Set `ANDROID_HOME` to the SDK directory. Compile SDK 37 satisfies the pinned OkHttp Android dependency; target SDK remains 36 and minimum SDK remains 26. From the repository root, [generate the Android bindings](development.md#regenerate-protobuf-bindings), then build and run the JVM tests with the pinned Gradle 9.5.0 wrapper.

```sh
apps/android/gradlew -p apps/android :app:testDebugUnitTest :app:assembleDebug \
  -ParcdosApiOrigin=https://drive.example.com \
  -ParcdosIssuer=https://auth.example.com/realms/home \
  -ParcdosClientId=arcdos-android
```

The API origin, issuer, and public client ID are build settings. They can also be set in the local Gradle user properties file. Keep the confidential client secret on the server. A build without the settings displays a configuration message. [AGP compatibility](https://developer.android.com/build/releases/agp-9-3-0-release-notes#compatibility) · [Gradle distribution checksums](https://gradle.org/release-checksums/)

Install `apps/android/app/build/outputs/apk/debug/app-debug.apk` on a device or emulator using `adb install`. Use synthetic files to verify MFA sign-in, folder paging, rename and trash, a preview and saved download, and journal sync across app restarts. Interrupt an upload by switching the device offline, then reconnect and verify that **Resume** publishes the original bytes. Lock and unlock the app with the device prompt. Sign out and verify that opening files requires signing in again.

The app encrypts saved credentials with a key that can be unwrapped only with an Android Keystore private key authorized by the system prompt. Unlock supports a strong enrolled biometric, such as a supported fingerprint, and offers the device credential on Android 11 and later. Android 8–10 require strong biometrics for this saved-session path. Signing out clears the app's local credentials and journal. Sign out while unlocked if you want ArcDOS to attempt token revocation at Keycloak. The Keycloak browser SSO session is separate.
