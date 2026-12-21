# AppNotificationManager technical probe

This is an isolated Windows App SDK 2.7.2 probe for issue #283. It does not
connect the production Tauri runtime or the M3a notification contract.

The probe generates Rust bindings from the Foundation package metadata with
`windows-bindgen`. The metadata is read from
`%USERPROFILE%\.nuget\packages\microsoft.windowsappsdk.foundation\2.7.2\metadata`
by default. Set `WINDOWS_APP_SDK_FOUNDATION_METADATA` to use another package
cache.

```powershell
cargo run --manifest-path tools/appnotification_probe/Cargo.toml
```

The runtime path needs the Foundation native files next to the executable and
the generated WinRT registration manifest embedded in the executable. The
staging helper creates the files and can generate the manifest. Embedding it
requires the Windows SDK `mt.exe` tool.

The Windows CI jobs restore the Foundation NuGet package with
`scripts/restore_windows_app_sdk_foundation.ps1` and stage the x64 runtime before
the Tauri checks and NSIS build. To reproduce that prerequisite locally, run:

```powershell
./scripts/restore_windows_app_sdk_foundation.ps1
./scripts/stage_windows_app_sdk_self_contained.ps1
```

```powershell
$manifest = (Resolve-Path tools/appnotification_probe/target/debug).Path + '\appnotification-probe.exe.manifest'
./scripts/stage_windows_app_sdk_self_contained.ps1 -ManifestPath $manifest
Get-ChildItem app/src-tauri/resources/windows-app-sdk -File |
  Where-Object Name -ne inventory.json |
  Copy-Item -Destination tools/appnotification_probe/target/debug -Force
& mt.exe -nologo -manifest $manifest -outputresource:tools/appnotification_probe/target/debug/appnotification-probe.exe
./tools/appnotification_probe/target/debug/appnotification-probe.exe
```

`--show` continues into `Register`, `Show`, and cleanup. It waits for an
optional click before calling `UnregisterAll` and `Unregister`.

The current validation reaches `IsSupported()` after manifest embedding. On
the development machine, `AppNotificationManager::Default()` still returns
`E_ACCESSDENIED` in an unpackaged probe. A clean installed NSIS executable must
be used to determine whether the remaining requirement is the final executable
manifest, installer registration, or an OS policy. This result is deliberately
left as a blocking technical finding for #283.

