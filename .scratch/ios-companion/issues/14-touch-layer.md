# Touch layer, safe areas and iPad keyboard commands

Status: ready-for-human
Blocked by: 01
Milestone: M3

## Goal

Every existing screen is usable by touch on an iPad, and iPad keyboards get the same commands as the Mac menu.

## Scope

- `src/app.html:6`: `viewport-fit=cover`. Pad the shell, toaster and full-screen covers with `env(safe-area-inset-*)`.
- Replace `100vh` with `100dvh` in Shell, DataList, plan compare, scan PageView, Mark, People and QuickLog. Dialogs follow `visualViewport` for the keyboard.
- `@media (pointer: coarse)` in `src/app.css`: 44 pt targets for button sizes, inputs, `.select`, `.tick`, `.pill`, DataList sort buttons and the Palette pin; inputs stay at 16 px.
- Move hand-written `:hover` rules (`.lift`, DataList rows, Shell nav, TaskRow, compare rows, Folders, Palette) inside `@media (hover: hover)`.
- Press effect (`src/app.css:161-167`) from a `pointerdown` class, cancelled on scroll, with `-webkit-tap-highlight-color: transparent`.
- Hide `<kbd>` hints without a hardware keyboard.
- Palette pin becomes a real button. Add a touch path for Command-click in Profile.
- `UIKeyCommand` bridge in Swift that dispatches `app-command` for New, Log, Save, Undo, Find, Settings, Lock and Search.

## Acceptance criteria

- On an iPad Simulator in portrait and landscape, every route renders with no content under the status bar or home indicator.
- A scripted check finds no tappable element smaller than 44 by 44 pt on coarse-pointer screens.
- No row stays highlighted after a tap.
- Holding Command on an iPad keyboard lists Nura's commands, and each one works.
- The Mac app looks unchanged in screenshots of Today, Customers and a customer profile.

## Notes

Files: `src/app.html`, `src/app.css`, `src/lib/app/{Shell,DataList,Palette,Island}.svelte`, `src/lib/components/ui/button/button.svelte`, `src/lib/components/ui/dialog/dialog-content.svelte`, `src/lib/app/shortcuts.ts`, `src/lib/customers/Profile.svelte`, `src-tauri/swift/ios/KeyCommands.swift`.
