#!/bin/sh
# Writes the docs of the demo's modules as a static site, the same pages the engine's
# `luna.docs_http` server serves (default directory examples/fps-and-replay/web/docs):
#
#     tools/docs_export.sh [dir]
#     python3 -m http.server 8080 -d examples/fps-and-replay/web    # then open /docs/
exec cargo run -q -p fps-and-replay --example docs_export -- "$@"
