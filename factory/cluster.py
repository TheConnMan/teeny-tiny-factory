"""Each attempt has a distinct name and a revocable, run-scoped grant."""
import hashlib
import hmac
import time
from pathlib import Path

import httpx


class Cluster:
    def __init__(self, config):
        self.key = config["TF_WORKER_SECRET"].encode()
        if len(self.key) < 32:
            raise ValueError("Use a random worker secret of at least 32 bytes.")
        self.image = config["AGENT_IMAGE"]
        self.internal = "http://" + (config.get("TF_GATE_HOST") or config["FACTORY_SERVICE_HOST"]) + ":8081"
        self.sa = Path("/var/run/secrets/kubernetes.io/serviceaccount")
        namespace = (self.sa / "namespace").read_text().strip()
        self.url = f"https://kubernetes.default.svc/apis/batch/v1/namespaces/{namespace}/jobs"
        import ssl
        self.client = httpx.Client(verify=ssl.create_default_context(cafile=str(self.sa / "ca.crt")), timeout=8)

    def token(self, job, attempt):
        return hmac.digest(self.key, f"{job}/{attempt}".encode(), "sha256").hex()

    def digest(self, job, attempt):
        return hashlib.sha256(self.token(job, attempt).encode()).hexdigest()

    def call(self, method, path="", data=None):
        try:
            token = (self.sa / "token").read_text().strip()
            r = self.client.request(method, self.url + path, json=data, headers={"Authorization": "Bearer " + token})
        except (httpx.HTTPError, OSError):
            raise RuntimeError("Kubernetes unavailable.") from None
        if r.status_code == 404 and method != "POST":
            return None
        if r.status_code == 409 and method == "POST":
            return
        if not r.is_success:
            raise RuntimeError("Kubernetes rejected the request.")
        return r.json()

    def _condition_ended(self, state):
        return any(c["type"] in ("FailureTarget", "Failed", "Complete", "SuccessCriteriaMet")
                   and c["status"] == "True" for c in state.get("conditions", []))

    def status(self, job, attempt):
        data = self.call("GET", f"/tf-{job}-{attempt}")
        if not data:
            return "missing"
        return "ended" if self._condition_ended(data.get("status", {})) else "running"

    def delete(self, job, attempt):
        if attempt:
            self.call("DELETE", f"/tf-{job}-{attempt}", {"propagationPolicy": "Background"})

    def _job_body(self, job, attempt, deadline, image):
        container = dict(name="agent", image=image, command=["python3", "/app/factory/worker.py"],
                         env=[dict(name="TF_INTERNAL", value=self.internal),
                              dict(name="TF_GRANT", value=self.token(job, attempt))],
                         resources=dict(requests=dict(cpu="500m", memory="768Mi"), limits=dict(cpu="1", memory="1Gi", **{"ephemeral-storage": "2Gi"})),
                         securityContext=dict(allowPrivilegeEscalation=False, capabilities=dict(drop=["ALL"])))
        pod = dict(automountServiceAccountToken=False, restartPolicy="Never", containers=[container],
                   securityContext=dict(runAsNonRoot=True, runAsUser=1000, seccompProfile=dict(type="RuntimeDefault")))
        template = dict(metadata=dict(labels=dict(app="agent")), spec=pod)
        spec = dict(backoffLimit=0, ttlSecondsAfterFinished=300, template=template,
                    activeDeadlineSeconds=max(1, deadline - int(time.time())))
        return dict(apiVersion="batch/v1", kind="Job",
                    metadata=dict(name=f"tf-{job}-{attempt}"), spec=spec)

    def start(self, job, attempt, deadline, image):
        self.call("POST", data=self._job_body(job, attempt, deadline, image))
