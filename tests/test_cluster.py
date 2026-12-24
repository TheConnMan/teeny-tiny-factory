"""Generated worker Job resources and scheduling fit without a cluster."""
import time

import httpx

from factory.cluster import Cluster


def cpu_millis(quantity):
    return int(quantity[:-1]) if quantity.endswith("m") else int(quantity) * 1000


def test_worker_job_requests_limits_and_three_fit_two_cpu_node(tmp_path):
    (tmp_path / "token").write_text("service-account-token")
    posted = []

    class Client:
        def request(self, method, url, json=None, headers=None):
            posted.append((method, url, json, headers))
            return httpx.Response(200, json={"kind": "Job"}, request=httpx.Request(method, url))

    cluster = object.__new__(Cluster)
    cluster.key = b"k" * 32
    cluster.image = "worker:v1"
    cluster.internal = "http://factory:8081"
    cluster.url = "https://kubernetes.default.svc/apis/batch/v1/namespaces/test/jobs"
    cluster.sa = tmp_path
    cluster.client = Client()
    cluster.start(7, 1, int(time.time()) + 300, "worker:v1")
    assert len(posted) == 1
    method, url, body, headers = posted[0]
    assert method == "POST" and url == cluster.url
    assert headers == {"Authorization": "Bearer service-account-token"}
    assert body["metadata"]["name"] == "tf-7-1"
    pod = body["spec"]["template"]["spec"]
    assert pod["automountServiceAccountToken"] is False
    assert pod["restartPolicy"] == "Never"
    container, = pod["containers"]
    resources = container["resources"]
    assert resources == {
        "requests": {"cpu": "500m", "memory": "768Mi"},
        "limits": {"cpu": "1", "memory": "1Gi", "ephemeral-storage": "2Gi"},
    }
    assert container["securityContext"] == {
        "allowPrivilegeEscalation": False,
        "capabilities": {"drop": ["ALL"]},
    }
    available = cpu_millis("2") - cpu_millis("200m")
    assert available == 1800
    assert 3 * cpu_millis(resources["requests"]["cpu"]) <= available
    env = {item["name"]: item["value"] for item in container["env"]}
    assert env == {"TF_INTERNAL": cluster.internal, "TF_GRANT": cluster.token(7, 1)}
