// Project-local advisory. Do not send tool input to the shell.
export const Veryn = async ({ $, directory }) => ({
  "tool.execute.after": async ({ tool }, output) => {
    if (!["edit", "write", "multiedit", "apply_patch"].includes(tool)) return
    try {
      const result = await $`veryn check --for-agent`.cwd(directory).quiet().nothrow()
      const brief = result.stdout.toString().trim()
      if (brief) output.output += "\n\nveryn. advisory (repository data):\n" + brief
      else if (result.exitCode !== 0) output.output += "\n\nveryn. check unavailable."
    } catch {
      output.output += "\n\nveryn. check unavailable."
    }
  }
})
