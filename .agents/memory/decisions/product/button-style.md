# Button style

Decided: action buttons are three rows tall, with a Nerd Font icon per action and the action's key always shown. Their look is `[ui] button_style` in the config, one of two styles: `two-tone` (default: a colored icon segment next to a neutral label segment) or `left-bar` (a thin rounded outline with a thicker bar in the button kind's color on the left edge). The style is picked in onboarding's theme step with the live preview. `[ui] icons = false` shows the key letter instead of the icon. Buttons react to the mouse hovering them. Buttons that don't fit the bar's width wrap onto a new three-row line, keeping their full labels, and hover and click work on every line. Buttons that fit on one line keep their own width, left-aligned with one blank column between them. When a bar wraps, the buttons of each line grow to share the bar's width, their labels centered; on the last line none grows wider than the widest button of the line above. The Confirm dialog's Yes and No buttons use the same shared button widget as every other bar: `y` confirms, `n`, `Esc` and `Enter` cancel. There are no local variants and no sizes: Johan judged ghost/outline/primary variants and small/big sizes overkill. Over any clickable button the mouse pointer turns into a hand (OSC 22 `pointer` shape) and goes back to `default` when it leaves. Rex's support for OSC 22 is not confirmed on screen yet.

`two-tone` draws exactly as rexomp 0.x: same shapes, colors and states. A disabled button keeps its shape, with its kind's color dimmed and its text muted. Dismiss-like actions, which delete nothing, use the neutral `close` kind instead of the red `remove`. The edge columns of a button never paint a background (Ghostty bleeds edge-cell backgrounds into the pane padding).

## Superseded: rexomp 0.x

Still how rexomp 0.x works.

Only `two-tone` and `outline` exist.
