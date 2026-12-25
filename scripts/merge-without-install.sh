#!/bin/sh
# Runs a hook's command, except at a clean merge where the frontend is not installed.
case "${GIT_REFLOG_ACTION:-}" in
merge* | pull*)
	if [ ! -d "$(dirname "$0")/../node_modules" ]; then
		echo "the frontend is not installed, so this check did not run on the merge"
		exit 0
	fi
	;;
esac
exec "$@"
