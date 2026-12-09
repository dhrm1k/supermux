# supermux

A terminal multiplexer with tabs, split panes, and program activity. Run `cargo run` to start it. Press **Ctrl-O** to open the theme picker.

## Tab labels

The tab bar starts with **❖**, a diamond representing the Super key. It appears
with a UTF-8 locale on graphical terminals whose fonts include the glyph.
The Linux virtual console, `TERM=dumb`, an unset `TERM`, and non-UTF-8 locales
use the text label `supermux`. If your font shows a missing-glyph box, run
`SUPERMUX_BRAND=text supermux` to use the text label. Narrow windows give
the space to the tabs.

Each tab shows the icon and name of the program in its focused pane. supermux
uses a program’s OSC 7501 app ID when available and reads the foreground
process group on Linux otherwise. For example, opening Neovim changes the
shell label to **✎ Neovim**. Returning to Bash restores **⌘ Bash**.
Activity badges include reports from every pane in the tab.

Press **Ctrl-T**, then **r**, to give a tab a custom name. Its icon still
follows the focused program. Save an empty name to restore automatic labels.

## Scrolling a pane

After running `cat file`, use the mouse wheel or a trackpad over the pane to
read earlier output. Each pane keeps up to 2,000 rows of history. For keyboard
scrolling, press **Ctrl-P**, then **Page Up** or **Page Down**. Press **Esc** to
leave Pane mode. Typing into a pane returns it to the live prompt. Programs
that request mouse input receive wheel events in the focused pane.

**Ctrl-G** toggles Lock. In Lock mode, keyboard shortcuts such as **Ctrl-P**
pass through to the focused program. Press **Ctrl-G** again to unlock.

## Bash prompt

Run `cargo run` to get the segmented Bash prompt in every tab and pane. supermux
loads your usual `~/.bashrc` before setting the prompt. It shows your user and
host, current directory, Git branch or detached commit, and the last command's
exit code when it fails. The prompt omits the badge for status 130, which Bash
commonly returns after **Ctrl-C**. You can still read that status with `echo $?`.
Use a Powerline-capable terminal font to render the arrow separators and branch
symbol.

A Git segment such as `main ↑1 +2 ~1 ?3` shows how far you are ahead
(`↑`) or behind (`↓`) the upstream branch and counts staged (`+`),
modified (`~`), untracked (`?`), and conflicted (`!`) entries. The
`*` marker counts stash entries. The Git segment only appears in a worktree. Green means clean, amber means
there are changes, and red means there are conflicts. Segment colors follow
the supermux theme you select.

### Prompt colors

Create `~/.config/supermux/prompt.toml`. If you set `XDG_CONFIG_HOME` to an absolute
path, use `$XDG_CONFIG_HOME/supermux/prompt.toml` instead.

```toml
show_context = false # Hide the user@host segment

[colors]
directory = "#4CAED1"
git_clean = "#75CEA0"
git_dirty = "#F2BD69"
failure = "#F28491"
```

The `[colors]` table also accepts `context`, `git_conflict`, and `text`.
Segment color settings set the background of their block and its outgoing
separator. If you leave out `text`, the pane background supplies the prompt ink.
Any segment color you omit follows the current supermux theme. Restart supermux after
editing the file to apply your overrides.

Existing `dmux` configurations also work. Supermux reads your previous prompt
settings, saved theme, and custom themes. Files in the `supermux` configuration
directory take precedence, and new theme selections are saved there.

## Custom themes

Create a TOML file in `~/.config/supermux/themes/`. If you set `XDG_CONFIG_HOME` to an absolute path, use `$XDG_CONFIG_HOME/supermux/themes/` instead.

Save this example as `mint-dusk.toml`.

```toml
extends = "aqua"
background = "#102020"
foreground = "#E1F4EB"
accent = "#80E2AD"
accent_text = "#09251A"
divider = "#42856B"
glow = "none"

[status]
working = "#9CD9FF"
blocked = "#FFD885"
error = "#FFA2AC"
```

The filename without `.toml` is the theme ID. Use lowercase letters, digits, hyphens, and underscores. Built-in IDs are reserved. All fields are optional. Omitted colors come from the built-in specified by `extends`, which defaults to `lagoon`.

| Field | Controls |
|---|---|
| `foreground`, `background` | Default pane text and background |
| `bar`, `tab` | Bars and inactive tabs |
| `accent`, `accent_text` | Highlights and highlighted text |
| `divider`, `glow` | Split dividers and optional gradient endpoint |
| `muted` | Secondary text |
| `ansi` | An array of 16 colors in ANSI index order, from standard black through bright white |
| `[status]` | `idle`, `working`, `done`, `blocked`, and `error` |

Write color values as quoted `"#RRGGBB"` strings. Set `glow = "none"` for solid dividers.

Open or reopen the picker with **Ctrl-O** to load new or edited files. Use the arrows to preview a theme, **Enter** to save it, and **Esc** to return to the applied theme. Run `supermux --list-themes` to list available IDs and see errors in any skipped files. Use `supermux --theme mint-dusk` to choose a theme for one launch.

## Terminal compatibility

Program activity accepts OSC 7501 reports with a payload of up to 1019 bytes.
supermux ignores longer reports to keep escape-sequence buffering bounded.
