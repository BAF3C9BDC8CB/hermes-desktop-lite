# Windows work screen

Hermes can use apps you already have open on a virtual display. Keep working on your main screen and follow progress in the floating preview. When the task ends, Lite returns your windows and closes the work screen.

## Setup

1. On Windows x64, open **Settings → Gateway connection → Computer use**. If **Install runtime** appears next to **Work display driver**, select it to download and install the .NET 10 Desktop Runtime from Microsoft. Skip this step if the .NET Desktop Runtime 8 or later is already installed.
2. Connect to a remote gateway with device support. In **Settings → Gateway connection → Computer use**, choose a device access level. Access includes terminal and file tools, so only allow permanent access for gateways you trust.
3. Under **Work display driver**, select **Install driver** and confirm the Windows administrator prompt. The screen may flicker while the layout changes. The driver stays installed between tasks.
4. Choose **Automatic** to prefer the work screen and allow fallback to the main screen. Choose **Work screen only** to block main-screen captures and foreground input.

On compatible gateways, Lite automatically installs and updates the computer control skill for the active profile by default. Start a new chat once the skill is ready. Lite preserves locked, disabled and customized copies.

## During a task

- **Preview** Drag the preview to move it or drag a corner to resize. Hiding the preview leaves the task running. Reopen it from the chat toolbar.
- **Personal assistance** Hermes can return a specific window for you to sign in or complete verification. Finish in the app, then click **Done, continue**. Other apps can stay on the work screen.
- **Pause and take back** Pause leaves the windows in place. Take back pauses control and returns the windows. Click **Resume** to continue.
- **Stop** Press Esc or click **Stop** to end computer use and close the work screen. You can uninstall the driver in **Computer use**.

Both screens share the Windows session, system input and clipboard. The preview stays local. Screenshots requested by the model go to the gateway and can include other windows or notifications. The work screen setting does not restrict authorized terminal and file tools.
