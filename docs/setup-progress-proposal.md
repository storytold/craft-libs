# Shared installation progress for the Craft Apps

This proposal gives the ArtCraft Launcher and the Craft Apps' own updaters a common
installation status view. Each app supplies its existing name, icon and package identity.
The first consumer is FigCraft in the Launcher. Other apps can adopt the view without
changing their release assets or asking users to reinstall.

## Shared view and backend

### What the backend reports today

- [`JobPhase`](../crates/update/src/protocol.rs) reports `Downloading`,
  `Reconnecting`, `Verifying`, `Waiting`, `Installing` and `Removing`.
  Downloads report byte counts, including the bytes retained while reconnecting.
  A download total of `0` means the size is unknown.
  `PAUSED` is a separate job outcome that allows a download to resume. Success,
  cancellation and failure are also outcomes.
- The app updater's [`Status::Ready`](../crates/update/src/updater.rs) means the
  update is waiting for the app to close. Windows then installs the update.
  Elsewhere the installed update takes effect on app restart.
- The app self-updater calls [`prepare_update`](../crates/update/src/self_update.rs)
  with a local `Stop` handle and discards its phase updates. The app view has no
  pause or cancel controls, and preparation errors all enter its failure path.
- Launcher guidance for an externally managed copy comes from
  [`managed_elsewhere(app, installed, false)`](../crates/update/src/install.rs)
  when it returns an update hint. It covers a detected system binary, an externally
  managed Flatpak or an Arch package from outside the app's release.
- The Windows MSI route currently reports both `3010` (restart required) and
  `1641` (restart initiated) as success.
- The macOS signature queue reports `Waiting` when busy and can honor
  cancellation before the check starts. The DMG attach mutex blocks within
  `Installing`, with no separate phase or cancellation while waiting for the lock.

### What the shared view would add

- Build the compact egui view alongside the shared updater UI in
  [`crates/update`](../crates/update). Use the `App` descriptor for the app name
  and package identity, the Launcher catalog or app host for the icon, and suite
  theme tokens for typography and controls. Fit the approved Windows
  layout at 400 × 150 logical pixels under ordinary settings, with room to grow for
  large text and longer translations. Follow host window conventions on Linux and macOS.
- Give reported phases an accessible status label. Draw the square-ended bar
  for measured progress, such as downloaded bytes with a known total. During
  `Reconnecting`, show a reconnecting label and keep the bar at its `done / total`
  position when the total is known. Use status text alone where there is no measured
  progress, including Ready, Waiting, Verifying, externally managed copies and ended
  jobs. A job that ends `PAUSED` shows a paused label. Preserve the installer's
  error and any available log path in Details.
- Finer step text, such as separate labels for opening a DMG or staging files, would
  need new backend reporting. Adding variants to `JobPhase` is a breaking change: it
  is a public enum without `#[non_exhaustive]`, and consumers such as ArtCraft and the
  Launcher use it. Report such steps as an optional detail through a new callback or
  entry point beside `JobPhase`, using a `#[non_exhaustive]` type, and keep the
  existing variants and functions unchanged.
- Treat cancellation as a backend capability. Downloads can use pause or cancel
  controls where they are wired up. Offer cancellation during a queue wait or
  native transaction where that route supports it. Keep observing the job until
  the backend returns. Distinguish paused, cancelled, failed and successful jobs.
  A separate Windows restart result requires the backend to gain a
  restart-required result for `3010` and `1641`. Add it as a `#[non_exhaustive]`
  outcome type returned by new entry points beside the existing ones. The existing
  `Result<(), String>` functions keep their signatures and keep returning `Ok(())`
  for both codes, so current callers do not treat a completed install as a failure.
  A separate DMG attach wait indicator or cancel control requires the
  backend to report that wait or support cancelling it, respectively. Closing
  the view leaves the installer running, and any rollback message requires
  backend confirmation.
- In [`updater.rs`](../crates/update/src/updater.rs), share a `Stop` handle for each
  preparation attempt between the view and the worker and pass it to `prepare_update`. Forward its
  `JobPhase` updates to the view so it can offer pause and cancel where the route
  supports them. Report paused and cancelled results separately from failures,
  and let the user resume a paused download. On every resume, give the worker
  and view a fresh `Stop` and reuse the retained download data. Distinguish
  `PAUSED` after repeated connection stalls from a pause requested by the user.
- Keep discovery, package selection, version checks, download verification and
  installation in `craft-update`. The view consumes job state. Apps that already share
  the updater use the same view and need no separate installer profile. Web builds
  continue without a native updater.

## Platform routes

| Platform | Installation and update path | Progress in the shared view |
| --- | --- | --- |
| Windows | Use the existing MSI and `msiexec` path with transactional rollback. Retain the Windows permission prompt for all-users installs and updates that require elevation. Follow [the Windows install policy](installation-policy.md) for scope and destination. Preserve the installed copy's context and custom location on upgrade. Subject to maintainer acceptance, the policy would move a copy whose remembered folder is exactly `%ProgramFiles%\<App>\` to `%ProgramFiles%\ArtCraft\<App>` on its next update. | Show download bytes and queue status in the shared view. Defer to the native MSI UI when it is shown. For quiet per-user self-updates, explain the handoff before exit. The helper runs the MSI after the app closes, so the in-app view cannot show live transaction progress. Standalone MSI UI authoring remains in [#157](https://github.com/storytold/craft-libs/pull/157). |
| Linux | Route distro packages through the existing package-manager and polkit paths. Respect the source and scope of a Flatpak and leave externally managed packages to their owner. Keep the existing launcher-managed AppImage and sandbox tarball routes. | Use byte progress for launcher downloads. Use phase text for manager work and file staging unless the backend reports a real total. |
| macOS | Keep the release DMG and signed app bundle. Retain read-only attach, bundle identity and signature checks, existing location and staged replacement. The signing and notarization requirements for release artifacts stay in the release pipeline. | Show download bytes, then the reported phase. Opening the image, checking the signature and copying use Installing, with Waiting available for the signature queue. Retain the OS permission and trust experience. |

The FigCraft prototype used Windows Installer record callbacks to draw live MSI
progress. A later Windows-specific investigation can connect that signal to the
shared view through a reviewed adapter. Current `craft-libs` workspace policy forbids
new unsafe code, so direct Win32 bindings from the prototype cannot be moved as-is.
A native callback path needs an approved adapter boundary and parity with the
existing MSI route for elevation, cancel and rollback, repair, busy files,
restart-required results and unattended installs. Keep #157 independent.

## Optimizing Linux and macOS

Measure the existing backend before adding work to it. Record download, checksum,
queue wait, staging/copy and commit times separately. On macOS also record DMG attach,
bundle verification and detach. Compare cold and cached runs on the same release and
hardware, including a large Craft app. Record wall time, downloaded bytes, peak RSS
and peak temporary disk use. Measure the window's first paint before starting disk or
network work. Use local diagnostic logs for the benchmark.

- **Both platforms:** reuse the existing HTTP resume and verified cached-file path.
  Keep transfers and disk work off the UI thread. Coalesce progress updates so the
  UI sleeps while idle. Reuse the verified local payload across the operation.
  Optimize repeated reads only after measuring them and preserving final digest checks.
- **Linux:** retain the package manager's download cache, dependency resolution and
  per-manager write lock. For managed AppImages, measure the cost of the verified
  download and the copy from cache to staging in the destination directory.
  Compare a reflink against the current copy path when cache and staging share
  a filesystem that supports it. Keep ordinary copy as the fallback, preserve
  executable permissions and keep the atomic rename from staging to destination.
  Test interruption, cross-device paths and filesystems without reflinks.
- **macOS:** retain the disk-image attach lock and signature queue, which serialize
  conflicting work. Measure wait time separately from attach, signature checking
  and copy time. Tune download concurrency around the native queues only if
  batch benchmarks improve. Preserve full bundle verification and staged
  replacement. Compare on Apple Silicon and an Intel Mac where supported, including
  low disk space and cancellation while waiting in the signature queue.

## Adoption and verification

1. Land the shared view with a FigCraft opt-in in the Launcher. Auto-select the same
   package and architecture as the current path. Exercise clean install, update,
   cancellation, a running app and failures. Test keyboard focus, screen-reader
   labels, window scaling and long text. Keep the existing view usable if the pilot
   needs to be disabled.
2. Qualify Linux on a Debian-family package, an RPM-family package, Flatpak and
   AppImage. Qualify macOS with a signed and notarized release DMG from Finder and
   through the Launcher. In both cases confirm that an interrupted operation leaves
   the previous working application and user data intact and that the correct
   version is detected after success.
3. Adopt across apps through the normal shared dependency roll and a consumer
   smoke test per supported route. Verify phase updates, pause and resume, and
   cancellation in the app self-updater. Include an app with former package names
   or a custom bundle ID to catch accidental identity changes. Keep performance
   work separate and attach before/after measurements for each optimization.

Windows prototype evidence in Sandbox includes a clean per-user install of FigCraft
0.18.1, repair of a missing executable and uninstall, plus a clean FilmCraft install
and uninstall. The first machine-wide FigCraft repair returned MSI 1603 at
ProcessComponents: Windows Installer looked for the original source filename
during SecureRepair. After the prototype preserved that filename, a repair of
FigCraft installed from the unrenamed release MSI kept the same machine scope,
install path and executable hash. Removal then passed. Renamed source packages
and elevation from a standard account still need coverage. The Windows installation
inventory reports passing repairs for the released FigCraft MSI in both scopes.
The unsuccessful prototype run encountered a source filename mismatch.

The local Windows x64 prototype verified embedded release packages during preflight.
The [Windows installation policy inventory](windows-installation-adoption.md)
tracks release MSI coverage. Runtime qualification remains app-specific.\nSynthetic MSI cases covered upgrade,
cancellation and rollback, removal and busy files. Linux and macOS runtime and
benchmark results are pending.
