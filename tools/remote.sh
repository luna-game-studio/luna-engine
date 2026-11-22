#!/bin/sh
# Copies the working tree to the build machine and runs one command there, so builds and
# tests happen on the machine with the GPU and the cores, not on the editing machine:
#
#     tools/remote.sh cargo test --workspace
#     tools/remote.sh cargo clippy --workspace --all-targets
#     tools/remote.sh                      # a shell on the build machine
#
# Uncommitted changes go too, so what runs there is what is being edited. The build machine
# keeps its own target directory, so only changed files cross the network. Login is by SSH
# key. LUNA_BUILD_HOST and LUNA_BUILD_DIR override the host and the tree's directory, and a
# `env.sh` beside that directory is sourced first when it exists, for settings that belong to
# one machine's drivers. LUNA_BUILD_DIR is relative to the build machine's home or absolute,
# never `~/...`.
#
# It always copies the whole checkout it lives in, whatever directory it is started from, and
# two runs into the same directory take turns, so one never tests the other's files. The one
# that has to wait says so, and waits as long as the other runs: a shell left open on the build
# machine keeps every later run into its directory waiting.
set -eu

cd "$(dirname "$0")/.."

host=${LUNA_BUILD_HOST:-loki@192.168.50.202}
dir=${LUNA_BUILD_DIR:-luna-build/luna-engine}
case $dir in
    /*) beside=$(dirname "$dir") ;;
    *) beside=\$HOME/$(dirname "$dir") ;;
esac
env=${LUNA_BUILD_ENV:-$beside/env.sh}

# Held by this shell until the remote command ends. ssh runs as its child, never in its place:
# ssh closes every descriptor above stderr as it starts, so an ssh that replaced the shell would
# drop the lock before the remote command ran.
exec 9>"${TMPDIR:-/tmp}/luna-remote-$(printf '%s' "$host:$dir" | tr -c 'A-Za-z0-9' _).lock"
flock -n 9 || {
    echo "remote.sh: waiting for another run into $host:$dir to end" >&2
    flock 9
}

# Compared by content and stamped on arrival: a file edited while an earlier run was building
# would otherwise arrive older than what that run built, and cargo would not rebuild it.
# The caches are perishable: a directory gone from the checkout goes there too, its cache with
# it, where a plain exclude would keep the directory and break the workspace.
rsync -rlpcz --mkpath --delete \
    --exclude=/target --exclude=/.git --filter='-p .luna-cache' \
    --exclude=/.claude --exclude=/.pi \
    --exclude=/examples/fps-and-replay/web/pkg --exclude=/examples/fps-and-replay/web/docs \
    ./ "$host:$dir/"

if [ $# -eq 0 ]; then
    ssh -t "$host" "cd '$dir' || exit 1; . ~/.cargo/env 2>/dev/null; [ -f \"$env\" ] && . \"$env\"; exec \${SHELL:-sh} -l"
    exit
fi

cmd=
for arg in "$@"; do
    cmd="$cmd '$(printf '%s' "$arg" | sed "s/'/'\\\\''/g")'"
done
ssh "$host" "cd '$dir' || exit 1; . ~/.cargo/env 2>/dev/null; [ -f \"$env\" ] && . \"$env\"; $cmd"
