# Windows work screen

Hermes can use apps you already have open on a virtual display. Keep working on your main screen and follow progress in the floating preview. When the task ends, Lite returns your windows and closes the work screen.

## Setup

1. On Windows x64, open **Settings → Gateway connection → Computer use**. Lite includes the desktop runtime.
2. Connect to a remote gateway with device support. In **Settings → Gateway connection → Computer use**, choose a device access level. Access includes terminal and file tools, so only allow permanent access for gateways you trust.
3. Under **Work display driver**, select **Install driver** and confirm the Windows administrator prompt. The screen may flicker while the layout changes. The driver stays installed between tasks.
4. Choose **Automatic** to prefer the work screen and allow fallback to the main screen. Choose **Work screen only** to block main-screen captures and foreground input.

If activation fails, Hermes can read the diagnostic summary in the error. Select **Check display** or run `lite-control diagnose` to inspect the driver version and display paths without opening the work screen. Use **Copy report** to share the result.

Lite selects the compatible driver on a fresh Windows 10 installation. If the installed driver has no virtual output, end computer use and select **Check display**. Choose **Install compatible driver** or **Restart virtual driver** as offered. Confirm the Windows administrator and device installation prompts and wait for the check to finish. The screen may flicker.

On compatible gateways, Lite automatically installs and updates the computer control skill for the active profile by default. Start a new chat once the skill is ready. Lite preserves locked, disabled and customized copies.

## Local events

With computer access enabled, events work in all three display modes. Switch to a new profile’s chat tab to trigger its skill check. For editable custom copies, use **Add event guide** in **Computer use**.

Ask Hermes to run `lite-event capabilities` and `lite-event help` in the target chat’s device terminal (`device="user"`). Programs started there inherit the connection and chat binding without a separate login. Lite does not require Python. Python scripts can use `lite-event python > lite_events.py` in an empty task directory. Other languages can run the executable in `HERMES_LITE_EVENT_CLIENT` with `--lite-event request` and exchange UTF-8 JSON over stdin and stdout.

Only the originating chat is notified. The notification contains an event ID. Reading its data sends the content to the gateway. Minimize the payload, coalesce related events and save progress locally. Back off on busy or uncertain delivery and reuse the same key and payload. Admission does not confirm completion.

Version 2 buffers up to 128 pending events per chat even when busy or offline. A wake can contain up to eight IDs from one channel. Reuse the same key and data on retries. An ok response allows the producer to continue. Queued means locally stored, accepted means admitted by the gateway, and ack confirms processing. Check `lite-event status`.

**Computer use** shows channel names and queue counts. Close a channel individually to revoke it. Interrupting a turn or returning a window does not end the watch. Use `lite-event create NAME --until UNIX_SECONDS` for a shift cutoff, enforce the same deadline in the producer and stop the producer when ending a watch.

Lite stores channel state and pending data under Windows user protection. Reconnecting to the same gateway on this device restores valid channels to their original profile and chat. Producers must buffer locally while Lite is closed. Lite does not start a producer that has exited.

An idle chat wakes on delivery. A busy chat uses its own profile’s busy input setting. Interrupt asks Hermes to prioritize the update, Steer adds it to the current task, and Queue waits for earlier work to finish. A running tool may still complete. Actions already taken cannot be undone by a new event.

If an interrupt or steer has no definite receipt, Lite marks the delivery unconfirmed. Check `lite-event list` for `uncertain=true`, then compare the chat history and actual progress before acting.

## Action feedback

The local Lite engine handles both primary and work displays. The gateway calls `lite-control.exe` through the `cua-driver` compatibility command for discovery, sessions, screenshots, element tokens and input. Tokens belong to one session, target window and observation. Capture again after moving a window or changing the page.

Use `cursor` for the local visual pointer, `hover` to post pointer motion, and `inspect --tree --labels` for the accessible control hierarchy with names. Check `tree.truncated`. Use the gateway's authorized foreground route for system input.

Use `lite-control request` with `command: "sequence"`, one target, its revision and an `actions` array for up to 64 predictable steps. Each item supplies an `action` and its own arguments. Combine clicks, drags, scrolling, keys and control actions. Split the sequence whenever the next decision requires new visual information. On interruption, check `completed`, the one-based `failed_step` and the current state before resuming.

Append `--after auto` to a local `lite-control` input for a settled frame and a fresh revision. Add `--output` with a new absolute PNG path to save the image. With `--crop`, add the `image_region` offset to local image coordinates. Wait for pixels to change, a window to appear or close, or a named element to appear or become enabled. Check `wait.matched` before continuing. A timeout does not undo an input.

`inspect` lists actions supported by each control. Read a field or grid cell, set a toggle, select an item, expand a node or adjust a value. `fill` verifies up to eight empty fields one by one. Completed fields remain populated on interruption. Check the form before submitting separately.

## During a task

The preview shows the agent pointer, clicks and a short drag trail. Feedback fades when idle. On the primary display, independent mode returns the mouse after foreground gestures if you have left it untouched. Shared mode leaves it at the endpoint. Background control actions leave the Windows pointer in place.

Lite can compensate for missing movement, clicks, physical drags and vertical scrolling on compatible precision touchpads during work-screen touch input.

After handing off a window, use `computer_use` capture with `app="screen"` and `mode="vision"` to see the whole work display, including menus and dialogs. Recapture the target window before window input. Display and window images have different coordinate origins.

Use `lite-control inspect` for accessible controls. For a work-screen stroke use `lite-control drag --window HWND --revision REV --path "M 40 80 Q 60 20 100 80"`. Automatic routing chooses window messages or touch. Verify the result visually. Explicit pen input can take over the system cursor. If a dialog is missing, check all displays and confirm its owner. In smart mode a window can stay on the main monitor while another is on the work screen.

- **Preview** Drag the preview to move it or drag a corner to resize. Hiding the preview leaves the task running. Reopen it from the chat toolbar.
- **Personal assistance** Hermes can return a specific window for you to sign in or complete verification. Finish in the app, then click **Done, continue**. Other apps can stay on the work screen.
- **Pause and take back** Pause leaves the windows in place. Take back pauses control and returns the windows. Click **Resume** to continue.
- **Stop** Press Esc or click **Stop** to end computer use and close the work screen. You can uninstall the driver in **Computer use**.

Both screens share the Windows session, system input and clipboard. The preview stays local. Screenshots requested by the model go to the gateway and can include other windows or notifications. The work screen setting does not restrict authorized terminal and file tools.

## LiteDisplay lab build

Use a Windows test machine with a separately installed LiteDisplay protocol 1 driver. From the desktop client checkout, build with the LiteDisplay 0.7.0 SDK in an isolated profile.

```powershell
.\scripts\pack-work-screen.ps1 -LiteCUA ..\..\..\LiteCUA -LiteDisplaySdk ..\..\..\LiteDisplay
cargo --config "profile.litedisplay.inherits='release'" build --profile litedisplay --features litedisplay --locked --bin hermes-desktop-lite
```

Run the client under `target/litedisplay` and choose work-screen-only control. The driver check verifies the interface. Starting a work session also requires an extended display and a first frame. Keep the test console awake and unlocked. End all work sessions before switching builds.

## Build

The Windows client embeds `assets/device/work-screen-x64.zip`. To rebuild the engine, use PowerShell 7, the Windows x64 MSVC Rust toolchain and a checkout of [LiteCUA](https://github.com/hejuntt1014/LiteCUA). Run `./scripts/pack-work-screen.ps1 -LiteCUA <path-to-LiteCUA>` from the desktop client repository before building the client. The script verifies and embeds the signed display drivers for Windows 10 and 11.
