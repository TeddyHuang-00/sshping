#!/bin/bash
# Test: Ctrl-C
# Verifies that an interrupted run prints the results so far
set -euo pipefail

source /tmp/sshping-ci/sshd-env.sh 2>/dev/null || bash "$(dirname "$0")/../setup-sshd.sh"
source /tmp/sshping-ci/sshd-env.sh

echo "--- Test: Ctrl-C ---"

# Ends the run with the signal that Ctrl-C sends
STATUS=0
OUTPUT=$(timeout --preserve-status --signal INT 5 $BINARY -o json --agent false -i "$SSH_KEY_PATH" -r echo -c 1000000000 "localhost:$SSH_PORT") || STATUS=$?
echo "$OUTPUT"

if [ "$STATUS" -ne 130 ]; then
	echo ">>> FAIL: Expected exit status 130, got $STATUS"
	exit 1
fi
if echo "$OUTPUT" | jq -e '.echo_test' >/dev/null; then
	echo ">>> PASS: The results so far were printed"
else
	echo ">>> FAIL: No results were printed"
	exit 1
fi
