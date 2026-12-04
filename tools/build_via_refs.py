import os
import sys
import json

# Usage: build_via_refs.py <the-via/keyboards checkout>/src > src/via_meta_refs.json
#        build_via_refs.py <the-via/keyboards checkout>/v3  > src/via_v3_meta_refs.json

def load(path, file):
    with open(f"{path}/{file}") as fd:
        data = json.loads(fd.read())
    return int(data['vendorId'].lower(), 16), int(data['productId'].lower(), 16)

root = sys.argv[1].rstrip('/')
if os.path.basename(root) not in ('src', 'v3') or os.path.basename(os.path.dirname(root)) != 'keyboards':
    sys.exit('expected a path ending in keyboards/src or keyboards/v3')
cut_len = len(root) + 1
refs = {}

for (path, dirs, files) in os.walk(root):
    for file in files:
        if file.endswith('.json'):
            vendor_id, product_id = load(path, file)
            refs[f"{vendor_id:#06x}_{product_id:#06x}"] = f"{path[cut_len:]}/{file}"

print(json.dumps(refs, indent=4))
