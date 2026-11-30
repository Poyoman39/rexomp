# Button style

Decided: action buttons are three rows tall, with a Nerd Font icon per action and the action's key always shown. Their look is `[ui] button_style` in the config: `two-tone` (default: a colored icon segment next to a neutral label segment) or `outline` (a colored rounded outline that fills on hover). `[ui] icons = false` shows the key letter instead of the icon. Buttons react to the mouse hovering them. Buttons that don't fit the bar's width wrap onto a new three-row line, keeping their full labels, and hover and click work on every line.
