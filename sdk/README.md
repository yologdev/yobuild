# The plugin SDKs yobuild ships

Copies of yoagent-plugins' SDKs (yoagent `cd5c53a`,
`integrations/yoagent-plugins/sdk/`), unchanged, so a `plugin = "./file"`
in a manifest can `import { definePlugin } from "yoagent-plugin"` (Node) or
`import yoagent_plugin` (Python) with nothing installed:

- `node/yoagent-plugin.mjs`, `node/yoagent-plugin.d.mts`
- `python/yoagent_plugin.py`

`node/register.mjs` and `node/resolve.mjs` are yobuild's: Node loads them
before the plugin, and they resolve `yoagent-plugin` to the copy here when
the plugin's own package has none.

Update them by copying again from the yoagent commit Cargo.toml pins; a
unit test in `src/run/process.rs` keeps the built-in copies equal to these
files.
