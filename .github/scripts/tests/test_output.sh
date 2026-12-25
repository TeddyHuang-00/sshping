#!/bin/bash
# Test: Output streams
# Verifies that stdout only carries the results, even if one test fails
set -euo pipefail

source /tmp/sshping-ci/sshd-env.sh 2>/dev/null || bash "$(dirname "$0")/../setup-sshd.sh"
source /tmp/sshping-ci/sshd-env.sh

echo "--- Test: Output streams ---"

STATUS=0
OUTPUT=$(run $BINARY -vvv -o json --agent false -i "$SSH_KEY_PATH" -c 50 -z /no/such/dir/file "localhost:$SSH_PORT" 2>/dev/null) || STATUS=$?
echo "$OUTPUT"

if [ "$STATUS" -ne 1 ]; then
	echo ">>> FAIL: Expected exit status 1 for the failed speed test, got $STATUS"
	exit 1
fi
if echo "$OUTPUT" | jq -e '.echo_test and (has("speed_test") | not)' >/dev/null; then
	echo ">>> PASS: stdout is valid JSON with the results of the echo test"
else
	echo ">>> FAIL: stdout is not the expected JSON"
	exit 1
fi
