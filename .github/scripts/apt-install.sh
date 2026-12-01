#!/usr/bin/env bash
# apt-get install that survives a flaky Ubuntu mirror: each download is retried by apt itself,
# and the whole install is tried three times (with a fresh package list) before the step fails.
# security.ubuntu.com is read through the runner's archive mirror (which carries the same
# -security pocket): when the security host went down (503 / dropped connections) every
# package with a security update failed to download and CI failed for nothing in the code.
set -u
echo 'Acquire::Retries "5"; Acquire::http::Timeout "20"; Acquire::https::Timeout "20";' | sudo tee /etc/apt/apt.conf.d/80-ci-retries >/dev/null
sources=$(ls /etc/apt/sources.list /etc/apt/sources.list.d/*.list /etc/apt/sources.list.d/*.sources 2>/dev/null)
mirror=$(grep -hoE 'https?://[a-z0-9.-]*archive\.ubuntu\.com/ubuntu/?' $sources 2>/dev/null | head -1)
if [ -n "$mirror" ]; then
  sudo sed -i -E "s#https?://security\.ubuntu\.com/ubuntu/?#${mirror%/}/#g" $sources
fi
for attempt in 1 2 3; do
  if sudo apt-get update -q && sudo apt-get install -y -q "$@"; then
    exit 0
  fi
  echo "::warning::apt-get install failed (attempt $attempt of 3); retrying in $((attempt * 30)) s"
  sleep $((attempt * 30))
done
echo "::error::apt-get install $* failed three times"
exit 1
