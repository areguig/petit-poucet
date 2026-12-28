# Add the petit-poucet widget to Ekiben: a guide for AI agents

You are an AI agent, and your user asked you to add the petit-poucet widget to [Ekiben](https://github.com/areguig/ekiben), a Mac menu bar app. Do the steps yourself; ask your user only where a step says so.

The widget shows how many notes were read today, what changed lately, and warns about sync conflicts and when many notes changed, or a long time passed, since the last cleanup. petit-poucet's own reminder at session start can come earlier: it also knows when a session's notes no longer fit.

## 1. Check the Mac

It needs Apple silicon and macOS 15 or later: `uname -m` prints `arm64`, and `sw_vers -productVersion` prints 15 or more. Otherwise tell your user and stop.

`~/.config/petit-poucet/config.toml` must exist. If it doesn't, petit-poucet isn't set up: offer to follow https://petit-poucet.hacklee.dev/install.md first.

## 2. Check Ekiben

- **Not installed** (no `Ekiben.app` in `/Applications` or `~/Applications`): ask your user, then run `brew install --cask areguig/tap/ekiben`. Without Homebrew, give them https://github.com/areguig/ekiben/releases/latest.
- **You have no `ekiben` MCP tools:** ask your user to open Ekiben and connect you on its **Agents** page. You may need a new session to see the tools; do the next steps there.

## 3. Download the widget

Download to a temporary folder first, so nothing is replaced yet:

```sh
new="$(mktemp -d)"
curl -fsSL -o "$new/template.json" https://raw.githubusercontent.com/areguig/petit-poucet/main/ekiben/template.json
curl -fsSL -o "$new/run.js" https://raw.githubusercontent.com/areguig/petit-poucet/main/ekiben/run.js
diff -r "$new" ~/.config/ekiben/templates/petit-poucet
echo "$new"
```

Read the downloaded `run.js` and tell your user in two lines what it reads and whether it sends anything. It should only read the petit-poucet config and vault. If it does more, stop and say so.

- **The template folder doesn't exist yet:** install the files.
- **`diff` prints nothing:** the widget is up to date; go to step 4.
- **`diff` shows differences:** it's an older version, or your user edited it. Show them the differences and install only if they agree.

To install, use the folder the last command printed:

```sh
mkdir -p ~/.config/ekiben/templates/petit-poucet
cp <folder>/template.json <folder>/run.js ~/.config/ekiben/templates/petit-poucet/
```

## 4. Add it

Call `list_widgets`. If `petit-poucet` is there, keep it: it uses the files in that folder. Otherwise call `add_from_preset`:

```json
{"preset": "petit-poucet", "id": "petit-poucet"}
```

## 5. Approve and check

Ekiben runs a script only after your user approves it, and asks again when the script changes. Ask them to click **Approve** on the widget. You can't do it for them.

Then call `get_widget` with the id `petit-poucet`: its health should be `fine`. Tell your user it's in the menu bar. If the widget warns about a cleanup, they can ask you to tidy their memory.
