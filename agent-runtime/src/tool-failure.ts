// Only classify diagnostics. A match never authorizes a command or a retry.
const remedies = {
  scope: "Check the approved path, role or credentials. Do not retry until authorization changes.",
  capacity: "Check space on the target volume or available slots. Do not repeat until capacity changes.",
  runtime: "Check the selected runtime, working directory and dependency manifest before retrying. Do not switch environments.",
  invalid: "Correct the named parameter or select an available capability before dispatch.",
  transport: "Respect the retry deadline. Verify the outcome of any possible side effect before repeating.",
  uncertain: "Read back the target before repeating. Continue independent work.",
  process: "Inspect the first diagnostic and its source before deciding on the next step.",
};
export function toolFailure(message: string) {
  const kind = /operation_uncertain|process_lost|result unknown/i.test(message) ? "uncertain"
    : /declined|permission|access.denied|unauthorized|forbidden|authentication|not_allowed|EACCES/i.test(message) ? "scope"
    : /ENOSPC|no space left|disk_full|storage_limit|_busy\b/i.test(message) ? "capacity"
    : /ModuleNotFoundError|MODULE_NOT_FOUND|command not found|runtime_unavailable|shell_unavailable|directory_invalid|cli_unavailable|no such file/i.test(message) ? "runtime"
    : /no_vision|not_supported|arguments_invalid/i.test(message) ? "invalid"
    : /ECONNRESET|ETIMEDOUT|network_failed|rate_limited|timeout/i.test(message) ? "transport" : "process";
  return {kind, action:remedies[kind]};
}
