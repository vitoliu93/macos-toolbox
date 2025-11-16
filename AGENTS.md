# The directory introduction

this is places where stored my personal utils shell scripts.

follow unix design pattern, every scripts here should be a tube, they can be combined easily.

in the beginning of the script, it should have clear, brief text about what the script does, its input and output.

# environment

MACOS, ARM-artchitecture;

# Tube (Filter) Requirements

All scripts in this folder must behave like Unix tubes (filters) so they compose well in pipelines.

1) I/O semantics
- Read from STDIN when piped; if an argument is provided, use the first non-flag argument as input.
- Never prompt interactively. If required input is missing, print a short error to STDERR and exit with a non‑zero code.
- Write only the program’s primary result to STDOUT. Send diagnostics, usage, and warnings to STDERR.
- Default to UTF‑8 for text processing. When byte‑wise operations are intended, document it explicitly.

2) Exit codes
- 0: success / condition true
- 1: success but negative/false condition (e.g., “not matched”)
- 2: usage error (bad/missing args)
- 3: runtime/environment error (missing dependency, permission, etc.)

3) Flags and UX
- Keep flags minimal. Prefer only `-q, --quiet` to suppress normal STDOUT and rely on exit codes.
- Do not implement `--help` for personal scripts; instead, put concise usage and notes in the header comments.
- Prefer stable, machine‑friendly output by default (no color, no extra prose). Detect TTY if you add human‑friendly formatting.

4) Safety and portability
- Use Bash with `#!/usr/bin/env bash` and `set -euo pipefail`.
- Treat input safely: `IFS=$'\n\t'` for loops; quote all expansions; avoid `for w in $(...)` on arbitrary text.
- Prefer POSIX tooling; if non‑POSIX deps are required (e.g., `perl`, `jq`), list them at the top comment under “Dependencies”.

5) Performance
- Stream when possible; avoid slurping whole STDIN into memory for large inputs.
- Keep startup time low; avoid spawning unnecessary subshells.

6) Header block (at top of every script)
- Name, one‑line summary
- Usage lines (arguments and STDIN form)
- Inputs/Outputs description
- Exit codes summary
- Dependencies (if any)

7) Examples (include a few in the help or README)
- Arg form: ``script.sh "input"``
- Pipe form: ``echo "input" | script.sh``
- Exit‑code use: ``script.sh -q ... && do_true || do_false``

8) Style
- No interactive prompts; no temporary files unless necessary (then use secure patterns).
- Deterministic output; avoid trailing spaces; end lines with `\n`.
- Keep functions small; hide complexity behind a simple interface (Unix philosophy).

Template (bash)

```bash
#!/usr/bin/env bash
# script_name.sh - One line summary
#
# Usage:
#   script_name.sh [options] [text]
#   echo "text" | script_name.sh [options]
#
# Input:  first arg or STDIN
# Output: primary result to STDOUT; diagnostics to STDERR
# Exit:   0=success/true, 1=false, 2=usage, 3=runtime
# Deps:   list external tools if any

set -euo pipefail
IFS=$'\n\t'

quiet=false

# parse flags (keep minimal)
while [ $# -gt 0 ]; do
  case "$1" in
    -q|--quiet) quiet=true; shift;;
    --) shift; break;;
    -*) echo "Error: unknown option: $1" >&2; exit 2;;
    *) break;;
  esac
done

# input: arg or stdin
if [ $# -gt 0 ]; then
  input="$1"
elif [ ! -t 0 ]; then
  input="$(cat)"
else
  echo "Error: no input. Provide an argument or pipe data." >&2
  exit 2
fi

# ... do work; set success=true/false
success=true

if "$success"; then
  $quiet || printf '%s\n' "result"
  exit 0
else
  $quiet || printf '%s\n' "other"
  exit 1
fi
```
- Always reply in Chinese