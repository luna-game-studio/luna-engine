#!/bin/bash
# Type-checks the rewritten examples against the sketch's declarations with TypeScript 5.9.
cd "$(dirname "$0")/../examples" || exit 1
exec taskset -c 16-31 npx -y -p typescript@5.9.3 tsc -p .
