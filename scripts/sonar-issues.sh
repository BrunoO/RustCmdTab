#!/usr/bin/env bash
# Fetch open/confirmed SonarCloud issues for BrunoO_RustCmdTab.
#
# Usage:
#   ./scripts/sonar-issues.sh
#   SONAR_QUALITY=MAINTAINABILITY ./scripts/sonar-issues.sh
#   SONAR_PROJECT=BrunoO_RustCmdTab ./scripts/sonar-issues.sh
#
# Uses SONARQUBE_TOKEN when present; public project issues work without it.

set -euo pipefail

PROJECT="${SONAR_PROJECT:-BrunoO_RustCmdTab}"
QUALITY="${SONAR_QUALITY:-}"
URL="https://sonarcloud.io/api/issues/search?componentKeys=${PROJECT}&statuses=OPEN%2CCONFIRMED&ps=100"
if [[ -n "${QUALITY}" ]]; then
    URL="${URL}&impactSoftwareQualities=${QUALITY}"
fi

python3 - "${PROJECT}" "${URL}" <<'PY'
import base64
import json
import os
import sys
import urllib.request

project, base_url = sys.argv[1], sys.argv[2]
headers = {}
token = os.environ.get("SONARQUBE_TOKEN")
if token:
    auth = base64.b64encode((token + ":").encode()).decode()
    headers["Authorization"] = f"Basic {auth}"

def get_json(url):
    request = urllib.request.Request(url, headers=headers)
    with urllib.request.urlopen(request) as response:
        return json.load(response)

analyses = get_json(
    f"https://sonarcloud.io/api/project_analyses/search?project={project}&ps=1"
)
if analyses.get("analyses"):
    latest = analyses["analyses"][0]
    print(f"Latest analysis: {latest.get('date')} ({latest.get('revision', 'unknown')[:7]})")

issues = []
page = 1
while True:
    url = f"{base_url}&p={page}"
    data = get_json(url)
    issues.extend(data.get("issues", []))
    if page * data.get("ps", 100) >= data.get("total", 0):
        break
    page += 1

print(f"Project: {project} — {len(issues)} open/confirmed issue(s)")
for issue in issues:
    component = issue.get("component", "").split(":")[-1]
    line = issue.get("line", "?")
    severity = issue.get("severity", "?")
    rule = issue.get("rule", "?")
    message = issue.get("message", "")
    print(f"- {component}:{line} [{severity}] {rule} — {message}")
PY
