# SPDX-License-Identifier: Apache-2.0
"""The person who looks after the data, for the test only: a sign-in of our own, as from a second
broker that Ferrum trusts. Writes FOLDER/jwks.json and prints a token. Needs pyjwt[crypto]."""

import json
import sys
import time
import uuid

import jwt
from cryptography.hazmat.primitives.asymmetric import rsa

key = rsa.generate_private_key(public_exponent=65537, key_size=2048)
jwk = json.loads(jwt.algorithms.RSAAlgorithm.to_jwk(key.public_key())) | {"kid": "k1", "alg": "RS256", "use": "sig"}
with open(f"{sys.argv[1]}/jwks.json", "w") as f:
    json.dump({"keys": [jwk]}, f)
now = int(time.time())
print(jwt.encode({"iss": "http://127.0.0.1:8777", "sub": "data-manager", "iat": now, "exp": now + 7200,
                  "jti": str(uuid.uuid4()), "ga4gh_passport_v1": []}, key, "RS256", {"kid": "k1"}))
