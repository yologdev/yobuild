// Node's resolve hook: "yoagent-plugin" is yobuild's copy of the SDK when
// the importing package has none of its own.
const SDK = new URL("./yoagent-plugin.mjs", import.meta.url).href;

export async function resolve(specifier, context, next) {
  if (specifier !== "yoagent-plugin") return next(specifier, context);
  try {
    return await next(specifier, context);
  } catch (error) {
    if (error?.code !== "ERR_MODULE_NOT_FOUND") throw error;
    return { url: SDK, shortCircuit: true };
  }
}
