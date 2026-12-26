set -euo pipefail
cd -- './__FOLDER__'
npm ci --no-fund --no-audit
npm test
