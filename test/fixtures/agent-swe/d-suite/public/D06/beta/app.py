import json
import sys

values = [int(value) for value in sys.argv[1:]]
print(json.dumps({"service": "beta", "average": max(values)}))
