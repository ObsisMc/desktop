#!/usr/bin/env bash
exec deno run -A "$(dirname "$0")/build.ts"
