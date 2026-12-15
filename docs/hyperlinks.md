wezterm has support for both implicit and explicit hyperlinks.

### Implicit Hyperlinks

Implicit hyperlinks are produced by running a series of rules over the output
displayed in the terminal to produce a hyperlink.  There is a default rule
to match URLs and make them clickable, but you can also specify your own rules
to make your own links.

As an example, at my place of work many of our internal tools use `T123` to
indicate task number 123 in our internal task tracking system.  It is desirable
to make this clickable, and that can be done with the following configuration
in your `~/.wezterm.lua`:

```lua
local wezterm = require 'wezterm'
local config = {}

-- Use the defaults as a base
config.hyperlink_rules = wezterm.default_hyperlink_rules()

-- make task numbers clickable
-- the first matched regex group is captured in $1.
table.insert(config.hyperlink_rules, {
  regex = [[\b[tt](\d+)\b]],
  format = 'https://example.com/tasks/?t=$1',
})

-- make username/project paths clickable. this implies paths like the following are for github.
-- ( "nvim-treesitter/nvim-treesitter" | wbthomason/packer.nvim | wezterm/wezterm | "wezterm/wezterm.git" )
-- as long as a full url hyperlink regex exists above this it should not match a full url to
-- github or gitlab / bitbucket (i.e. https://gitlab.com/user/project.git is still a whole clickable url)
table.insert(config.hyperlink_rules, {
  regex = [[["]?([\w\d]{1}[-\w\d]+)(/){1}([-\w\d\.]+)["]?]],
  format = 'https://www.github.com/$1/$3',
})

return config
```

See also [hyperlink_rules](config/lua/config/hyperlink_rules.md) and
[default_hyperlink_rules](config/lua/wezterm/default_hyperlink_rules.md).


### Explicit Hyperlinks

wezterm supports the relatively new [Hyperlinks in Terminal
Emulators](https://gist.github.com/egmontkob/eb114294efbcd5adb1944c9f3cb5feda)
specification that allows emitting text that can be clicked and resolve to a
specific URL, without the URL being part of the display text.  This allows
for a cleaner presentation.

The gist of it is that running the following bash one-liner:

```bash
printf '\e]8;;http://example.com\e\\This is a link\e]8;;\e\\\n'
```

will output the text `This is a link` that when clicked will open
`http://example.com` in your browser.

### Tau Blob Links

This fork recognizes plain-text and OSC 8 `tau-blob:` links with a 24-character
lowercase hexadecimal key. To open either kind of link from the terminal, set
`tau_blob_viewer` in `wezterm.lua`:

```lua
config.tau_blob_viewer = { 'xdg-open' }
```

List the viewer executable first, followed by any arguments. An empty list
(the default) disables the built-in handler.

On click, WezTerm runs `tau blob download <uri>` locally. The `tau` executable
that WezTerm finds on the GUI process's `PATH` must support this subcommand.
WezTerm appends the downloaded file's absolute path as a single argument to
the viewer command. Tau manages the downloaded file and its lifetime. Check
the WezTerm logs for download or viewer failures.

The [`open-uri` event](config/lua/window-events/open-uri.md) can override
click handling. If you replace the default hyperlink rules, use
`wezterm.default_hyperlink_rules()` as a base to keep plain-text Tau links
clickable.

#### Smoke test with stand-ins

On Linux, put these three stand-in executables in a scratch directory:

- Have `tau` check that it received `blob download tau-blob:0123456789abcdef01234567`,
  record the call, and print the absolute path to an existing file with a
  space in its name. End the output with LF.
- Have `viewer` record its arguments.
- Have `xdg-open` record every call.

Set `tau_blob_viewer = { 'viewer', '--example argument' }` in a temporary Lua
configuration. Put the scratch directory first on the GUI's `PATH` and start
a fresh WezTerm process with that configuration.

In the new window, paste these commands into a shell:

```sh
printf '<tau-blob:0123456789abcdef01234567>.\n'
printf '\033]8;;tau-blob:0123456789abcdef01234567\033\\blob\033]8;;\033\\\n'
printf '\033]8;;tau-blob:0123456789abcdef012345678\033\\invalid\033]8;;\033\\\n'
printf 'https://example.invalid/test\n'
```

Click each link in order and clear the recorded calls between checks:

1. **Plain-text Tau link:** Expect a call to `tau` and exactly two arguments to
   `viewer`: `--example argument` and the full file path, each as one argument.
2. **Valid OSC 8 Tau link:** Expect the same calls and arguments as in check 1.
3. **Malformed OSC 8 Tau link:** Expect no call to `tau` or `viewer`.
4. **HTTPS link:** Expect `xdg-open` to receive the URL. Only this case should call it.
5. **Handler returns false:** Set an `open-uri` handler that returns `false`
   and click a valid Tau link. Expect no call to `tau` or `viewer`.
6. **Empty viewer:** Remove the handler, set an empty `tau_blob_viewer`, and
   click a valid Tau link. Expect no call to `tau` or `viewer`.
