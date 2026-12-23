"""Read production metadata without writing credentials or API responses to CI logs."""
import json
import os
from pathlib import Path
import re
from urllib.error import HTTPError, URLError
from urllib.request import Request, urlopen

account = os.environ["CLOUDFLARE_ACCOUNT_ID"]
token = os.environ["CLOUDFLARE_API_TOKEN"]
if not re.fullmatch("[a-f0-9]{32}", account) or not token or any(c.isspace() for c in token):
    raise SystemExit("Check both production secrets for missing values or extra characters.")


def read(resource, label):
    request = Request(
        f"https://api.cloudflare.com/client/v4/accounts/{account}/{resource}",
        headers={"Authorization": f"Bearer {token}", "Accept": "application/json"},
    )
    try:
        with urlopen(request, timeout=20) as response:
            data = json.load(response)
    except HTTPError as error:
        raise SystemExit(f"Could not read {label} (HTTP {error.code}).") from None
    except (URLError, TimeoutError, ValueError):
        raise SystemExit(f"Cloudflare request failed for {label}.") from None
    if not data.get("success"):
        raise SystemExit(f"Could not read {label}.")
    print(f"Read access verified for {label}.")
    return data["result"]


domains = read("workers/domains", "Worker custom domains")
for site in ("docs", "app"):
    config = json.loads(Path(site, "wrangler.jsonc").read_text())
    name = config["name"]
    read(f"workers/scripts/{name}/deployments", name)
    for route in config["routes"]:
        if not any(d["hostname"] == route["pattern"] and d["service"] == name for d in domains):
            raise SystemExit(f"Expected custom domain missing for {name}.")
    for database in config.get("d1_databases", []):
        db = read("d1/database/" + database["database_id"], "D1")
        if db["name"] != database["database_name"]:
            raise SystemExit("Production D1 binding does not match the configured name.")
