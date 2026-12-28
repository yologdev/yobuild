// Loaded by yobuild before a Node plugin (`node --import`): lets the plugin
// import "yoagent-plugin" without installing it. A copy the plugin's own
// package installed wins (see resolve.mjs).
import { register } from "node:module";

register("./resolve.mjs", import.meta.url);
