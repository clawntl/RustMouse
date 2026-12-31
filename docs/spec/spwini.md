# spwini

`spwini.dll` reads and writes 3DxWare's registry settings. siappdll imports `UdInitGetHomeDirW` from it to find the server. `bins/spwini` implements all 83 exports. Addresses are for the x64 DLL 11.2.26171.3006 (SHA-256 `74e1b991…6f40`).

## Conventions [observed]

- Results: 0 success, 1 failure, 4 bad argument.
- Names, ordinals (1–85 without 35 and 36) and x86 argument sizes: `bins/spwini/exports.txt`. x86 exports are `__stdcall`, except `UdInitOpenSpwKey`, `UdInitCreateSpwKey` and `UdInitSetValue`, which are `__cdecl` and return only whether they failed.
- Base key: `software\3Dconnexion\3DxWare`. `UdInitSetCurrentApp(suffix)` appends to it for the whole process.
- All values are `REG_SZ`, numbers included (`%d`, `%ld`, `%x` or `%f`).
- Setters without `W` still take UTF-16. Getters without `W` return ANSI, and leave the output alone when they fail; the `W` ones store a default first.
- A missing value leaves a number output alone, except where a default is listed.

## Functions

| Functions | Value | Where |
|---|---|---|
| Set/GetHomeDir, SetVersion | `Home Directory`, `Version`; the getter needs both | set HKLM; get HKLM, then HKCU |
| Get3DxSoftwareHomeDirVersionW | `InstallLocation`, `DisplayVersion` of the installed "3Dconnexion 3DxWare 10" | HKLM Uninstall, Wow6432Node first |
| GetProductNameHomeDirW, GetProductNameValueW | any key and value | HKLM |
| GetCfgDirW | `CfgDirList\<id>`: `Name`, `Path` | HKLM, then HKCU |
| AddDevice, AddDeviceEx, Set/GetDevInfo, GetNumDevices | `NumDevices`; `Device <n>`: `Comm Port`, `Device String`, `Device Type`; AddDeviceEx also `Priority` = "A" | HKCU; getters also HKLM |
| Set/GetCurrentConfig | `Config`, default "any.scg"; the getter succeeds without the key but fails without the value | HKCU |
| Set/GetCurrentConfigEx, EnumCurrentConfigsW | `Applications\<app in lower case>` | HKCU |
| Set/GetDisabledConfigsW | `Disabled Configurations\<app in lower case>` | HKCU |
| Set/GetCurrentLocale | `CurrentLocale` (LCID); struct: name[0x200], code[8] ("en-US"), u32 LCID | HKCU |
| Set/GetWndCoordinate | `Tiny`/`Small`/`Large` + ` Window X`/`Y` for kind 1/2/3 | HKCU |
| KeepOnTop, DisplayAtStartup, Linear, DisableBeeps, DisableLEDs, SearchWarnOpt, AutoSave | `Keep On Top`, `Display Window At Startup`, `Linear SpaceMouse Data`, `Disable Beeps`, `Disable LEDs`, `Search Warning Option`, `AutoSave` | HKCU |
| CapturedKeysEnabled | `Captured Keys Enabled`, default 1 | HKCU |
| LogLevel, LCDLayout | `LogLevel`, `LCD Layout`, hexadecimal | HKCU |
| NonlinearFactor | `Nonlinear Factor`, float | HKCU |
| DeadBand, USBDataRate, GetCatiaLocaleNumber | `DeadBand`, `USBDataRate`, `CATIALocale`, default 0 | HKCU, then HKLM |
| DisableOnScreenDisplay, DisableRadialMenus, GetDisableCATIASMProIsSPP | `Disable OnScreenDisplay`, `Disable RadialMenus`, `Disable CATIA SMPro is SPP`, default 0 | HKCU; HKLM only if HKCU has no key |
| GetControlLCDMon | `Control LCDMon`, hexadecimal, 3 if both keys exist without it | HKCU, then HKLM |
| Set/GetLogFileW | `LogFile`, 260 characters | HKCU |
| PersonalEditionDate, …DateOverride | `PersonalEdition`: `Date`, `DateOverride`; never creates the key | HKLM, HKCU |
| GetTrainerProgress | `software\3Dconnexion\3DxTrainer`: `Progress` | HKLM and HKCU |
| GetCleanSettingsInfo, GetAutoCheckForUpdates | default value of the subkey, and its last change | HKLM |
| Get3DxInfo | last change of `SOFTWARE\3Dconnexion`; its path argument must contain "3Dconnexion" but is otherwise unused | given root |
| Clean | deletes all settings, in both hives and registry views | HKCU, HKLM |
| Clean3Dx | deletes a key whose path contains "3Dconnexion" | given root |
| GetCurrentUser | Windows user name | — |
| Set/GetQuickTipEnabled | always fail | — |

## Differences from the stock DLL

- `UdInitGetCurrentConfigEx` (`0x180003950`) looks up an uninitialised buffer instead of the app's name. Ours looks up the app.

## Checks

- `bins/spwini/tests/settings.rs` runs on a redirected scratch registry.
- `cargo run -p tidy3dmouse-spwini --example spwprobe -- <dll>` prints what the getters of any spwini return and writes nothing. The stock x64 DLL and ours print the same on the dev machine.
