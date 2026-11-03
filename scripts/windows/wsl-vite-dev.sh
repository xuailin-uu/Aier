#!/usr/bin/env bash
set -euo pipefail

exec /bin/bash -lc 'exec pnpm desktop:dev'
