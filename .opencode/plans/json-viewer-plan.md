# JSON Viewer Implementation Plan

## Tool Name
`jq_viewer` (binary executable name: jq_viewer)

## Purpose
Simple CLI tool that accepts JSON input via pipe or argument, formats it with pretty printing, and outputs to stdout.

## Features
- Core functionality only (no extra features as requested)
- Accepts input both via pipe (`cat file.json | jq_viewer`) and as argument (`jq_viewer '{"key": "value"}'`)
- Pretty prints JSON with 2-space indentation
- Proper error handling with meaningful messages and exit codes
- Help flag (`-h/--help`) for usage information

## Implementation Details

### File Location
`src/bin/jq_viewer.rs`

### Dependencies
Uses existing `serde_json = "1"` dependency already in Cargo.toml

### Code Structure
```rust
use std::io::{self, IsTerminal, Read};
use std::process::ExitCode;
use serde_json::Value;

// Input reading function (follows same pattern as existing tools)
fn read_input(arg: Option<&str>) -> Result<String, String> {
    if let Some(value) = arg {
        return Ok(value.to_owned());
    }

    if io::stdin().is_terminal() {
        return Err("Error: no input. Provide JSON as argument or pipe data.".to_owned());
    }

    let mut buffer = String::new();
    io::stdin()
        .read_to_string(&mut buffer)
        .map_err(|err| format!("Error: failed to read stdin: {err}"))?;
    Ok(buffer)
}

fn main() -> ExitCode {
    // Argument parsing
    let mut input_arg = None;
    let mut args = std::env::args().skip(1);

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                println!("jq_viewer - Simple JSON formatter");
                println!("Usage: jq_viewer [JSON_STRING]");
                println!("Or pipe JSON input: cat file.json | jq_viewer");
                return ExitCode::SUCCESS;
            }
            value if value.starts_with('-') => {
                eprintln!("Error: unknown option: {value}");
                eprintln!("Use --help for usage information");
                return ExitCode::from(2);
            }
            value => {
                input_arg = Some(value.to_owned());
                break;
            }
        }
    }

    // Read input
    let input = match read_input(input_arg.as_deref()) {
        Ok(input) => input,
        Err(err) => {
            eprintln!("{err}");
            return ExitCode::from(2);
        }
    };

    // Parse JSON
    let json: Value = match serde_json::from_str(&input) {
        Ok(json) => json,
        Err(err) => {
            eprintln!("Error: invalid JSON: {err}");
            return ExitCode::from(1);
        }
    };

    // Format and print
    match serde_json::to_string_pretty(&json) {
        Ok(formatted) => println!("{formatted}"),
        Err(err) => {
            eprintln!("Error: failed to format JSON: {err}");
            return ExitCode::from(1);
        }
    }

    ExitCode::SUCCESS
}
```

## Exit Codes
- `0`: Success
- `1`: Invalid JSON or formatting error
- `2`: Input error (no input, unknown option)

## Testing
1. Test pipe input: `echo '{"key": "value", "nested": {"array": [1, 2, 3]}}' | target/release/jq_viewer`
2. Test argument input: `target/release/jq_viewer '{"test": 123}'`
3. Test invalid JSON: `echo 'invalid' | target/release/jq_viewer` (should show error)
4. Test help: `target/release/jq_viewer --help`

## Build
`cargo build --release`

Binary will be available at `target/release/jq_viewer`
