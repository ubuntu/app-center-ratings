#!/usr/bin/env python3
# Copyright 2026 Canonical Ltd.
# See LICENSE file for licensing details.

"""Ratings Kubernetes sidecar operator; database credentials are not persisted by the charm."""

import base64
import json
import logging
import os
import re
import secrets
import socket
from typing import cast
from urllib.parse import quote, urlencode, urlsplit

import ops
from charms.data_platform_libs.v1.data_interfaces import OpsRelationRepository, SecretGroup
from charms.loki_k8s.v1.loki_push_api import LogForwarder
from charms.traefik_k8s.v0.traefik_route import TraefikRouteRequirer
from ops import pebble

logger = logging.getLogger(__name__)

SERVICE = "ratings"
PORT = 8080
DATABASE = "ratings"
DATABASE_SECRET_FIELDS = (
    "username",
    "password",
    "tls",
    "tls-ca",
    "uris",
    "read-only-uris",
    "entity-name",
    "entity-password",
)
PEERS = "ratings-peers"
INGRESS = "traefik-route"
JWT_LABEL = "ratings-jwt"
JWT_ID = "jwt-secret-id"
JWT_GENERATION = "jwt-generation"
READY_CHECK = "ratings-ready"
CA_PATH = "/etc/ratings/postgresql-ca.crt"


class ConfigurationError(ValueError):
    """Invalid operator configuration or provider connection data (safe to display)."""


def validate_database_name(name: str) -> str:
    """Restrict SQL database identifiers to a safe, unambiguous ASCII subset."""
    if not re.fullmatch(r"[a-zA-Z0-9_][a-zA-Z0-9_-]{0,62}", name):
        raise ConfigurationError(
            "database-name must contain 1-63 ASCII letters, digits, underscores or hyphens; "
            "the first character cannot be a hyphen"
        )
    return name


def validate_external_hostname(hostname: str) -> str:
    """Accept only ASCII DNS hostnames, safe to interpolate into a Traefik Host rule."""
    if not hostname:
        raise ConfigurationError("Set external-hostname when traefik-route is related")
    if len(hostname) > 253 or not all(
        re.fullmatch(r"[a-zA-Z0-9](?:[a-zA-Z0-9-]{0,61}[a-zA-Z0-9])?", label)
        for label in hostname.split(".")
    ):
        raise ConfigurationError(
            "external-hostname must be an ASCII DNS hostname (labels 1-63 characters, "
            "total at most 253); no URLs, ports, paths, wildcards or trailing dot"
        )
    return hostname.lower()


def postgres_uri(data: dict[str, str], database_name: str = DATABASE) -> tuple[str, str | None]:
    """Build a SQLx URI from the official relation fields, not provider admin credentials."""
    database_name = validate_database_name(database_name)
    endpoint = data["endpoints"].split(",")[0].strip()
    # Endpoints are host:port, not arbitrary URLs. Restrict authority syntax so
    # malformed provider data cannot inject user-info, a query, or another host.
    if not re.fullmatch(r"(?:[a-zA-Z0-9_.-]+|\[[0-9a-fA-F:]+\]):[0-9]+", endpoint):
        raise ConfigurationError("Database endpoint must be host:port (IPv6 must be bracketed)")
    if not 1 <= int(endpoint.rsplit(":", 1)[1]) <= 65535:
        raise ConfigurationError("Database endpoint port is out of range")
    if data.get("database", database_name) != database_name:
        raise ConfigurationError("Database provider returned a database other than database-name")
    tls = data.get("tls", "false").lower()
    if tls not in {"true", "false"}:
        raise ConfigurationError("Database provider returned an invalid TLS flag")
    ca = data.get("tls-ca") if tls == "true" else None
    if tls == "true" and not ca:
        raise ConfigurationError("Database TLS is enabled but the provider has not supplied tls-ca")
    query = {"sslmode": "verify-full" if ca else "disable"}
    logger.info(
        "database_uri decision=use_first_write_endpoint endpoint_count=%d sslmode=%s",
        data["endpoints"].count(",") + 1,
        query["sslmode"],
    )
    if ca:
        query["sslrootcert"] = CA_PATH
    username = quote(data["username"], safe="")
    password = quote(data["password"], safe="")
    database_path = quote(database_name, safe="")
    return f"postgresql://{username}:{password}@{endpoint}/{database_path}?{urlencode(query)}", ca


class RatingsTraefikRouteRequirer(TraefikRouteRequirer):
    """Scope the library's cached relation to its lifetime, even in a long-lived Harness."""

    def __init__(self, charm: ops.CharmBase, relation: ops.Relation):
        # The library has no relation setter. A public Ops identity per relation lets
        # us create a fresh requirer on recreation without mutating library internals.
        self.relation_id = relation.id
        self.handle_kind = f"RatingsTraefikRouteRequirer-{relation.id}"
        super().__init__(charm, relation, relation_name=INGRESS, raw=True)


class RatingsCharm(ops.CharmBase):
    def __init__(self, *args):
        super().__init__(*args)
        # Juju dispatch includes hooks handled only by the vendored libraries.
        if dispatch := os.environ.get("JUJU_DISPATCH_PATH"):
            logger.info("dispatch path=%s", dispatch)
        self.container = self.unit.get_container(SERVICE)
        self.log_forwarder = LogForwarder(self, relation_name="logging", forward_alert_rules=False)
        self.traefik_route: RatingsTraefikRouteRequirer | None = None
        for event in (
            self.on.install,
            self.on.start,
            self.on.config_changed,
            self.on.upgrade_charm,
            self.on.update_status,
            self.on.leader_elected,
            self.on.ratings_pebble_ready,
            self.on[PEERS].relation_created,
            self.on[PEERS].relation_joined,
            self.on[PEERS].relation_changed,
            self.on.database_relation_created,
            self.on.database_relation_joined,
            self.on.database_relation_changed,
            self.on[INGRESS].relation_created,
            self.on[INGRESS].relation_joined,
            self.on[INGRESS].relation_changed,
        ):
            self.framework.observe(event, self._on_reconcile)
        # Do not observe the library's ready event: it also fires on relation-broken.
        self.framework.observe(self.on[INGRESS].relation_broken, self._on_ingress_broken)
        self.framework.observe(self.on.database_relation_broken, self._on_database_broken)
        self.framework.observe(self.on[PEERS].relation_broken, self._on_peer_broken)
        self.framework.observe(self.on.secret_changed, self._on_secret_changed)
        self.framework.observe(self.on.rotate_jwt_secret_action, self._on_rotate_jwt)
        self.framework.observe(self.on.ratings_pebble_check_failed, self._on_check)
        self.framework.observe(self.on.ratings_pebble_check_recovered, self._on_check)
        self.framework.observe(self.on.stop, self._on_stop)

    def _log_hook(self, event: ops.EventBase) -> None:
        # Never log the event itself: action parameters and secret references are not safe.
        relation = event.relation if isinstance(event, ops.RelationEvent) else None
        logger.info(
            "hook event=%s leader=%s relation_id=%s remote_app=%s remote_unit=%s",
            event.handle.kind,
            self.unit.is_leader(),
            relation.id if relation else None,
            event.app.name if relation and event.app else None,
            event.unit.name if relation and event.unit else None,
        )

    def _configure_ingress(self, removed_relation_id: int | None = None) -> ops.StatusBase | None:
        relations = [
            relation
            for relation in self.model.relations[INGRESS]
            if relation.id != removed_relation_id
        ]
        if not relations:
            logger.info(
                "ingress decision=skip reason=no_relation removed_relation_id=%s",
                removed_relation_id,
            )
            return None
        config: dict = {"http": {"routers": {}, "services": {}}}
        status = None
        try:
            hostname = validate_external_hostname(cast(str, self.config["external-hostname"]))
        except ConfigurationError as exc:
            # Replace, rather than retain, any previously published hostname route.
            status = ops.BlockedStatus(str(exc))
        else:
            name = f"ratings-{self.model.uuid}-{self.app.name}-grpc"
            config["http"]["routers"][name] = {
                "rule": f"Host(`{hostname}`)",
                "entryPoints": ["websecure"],
                "tls": {},
                "service": name,
            }
            config["http"]["services"][name] = {
                "loadBalancer": {"servers": [{"url": f"h2c://{self.app.name}:{PORT}"}]}
            }
        if self.unit.is_leader():
            relation = relations[0]
            logger.info(
                "ingress decision=%s relation_id=%d hostname_present=%s reason=%s",
                "clear_route" if status else "publish_route",
                relation.id,
                bool(self.config["external-hostname"]),
                status.message if status else None,
            )
            if self.traefik_route is None or self.traefik_route.relation_id != relation.id:
                self.traefik_route = RatingsTraefikRouteRequirer(self, relation)
            self.traefik_route.submit_to_traefik(config)
        else:
            logger.info("ingress decision=skip reason=not_leader")
        return status

    def _jwt_secret(self) -> ops.Secret | None:
        peer = self.model.get_relation(PEERS)
        if not peer:
            logger.info("jwt decision=wait reason=no_peer_relation")
            return None
        secret_id = peer.data[self.app].get(JWT_ID)
        if secret_id:
            logger.info("jwt decision=load_published peer_relation_id=%d", peer.id)
            # Never replace a published secret silently: doing so invalidates all JWTs.
            return self.model.get_secret(id=secret_id)
        if not self.unit.is_leader():
            logger.info("jwt decision=wait reason=reference_unset")
            return None
        try:
            secret = self.model.get_secret(label=JWT_LABEL)
            logger.info("jwt decision=reuse_labelled_secret")
        except ops.SecretNotFoundError:
            logger.info("jwt decision=create_secret")
            secret = self.app.add_secret(
                {"jwt-secret": base64.b64encode(secrets.token_bytes(48)).decode("ascii")},
                label=JWT_LABEL,
                description="Shared Ratings JWT signing key; all units of this app are owners",
            )
        # Recover the same labelled secret after a hook failure between creation/publication.
        secret_id = secret.id or secret.get_info().id
        peer.data[self.app][JWT_ID] = secret_id
        peer.data[self.app].setdefault(JWT_GENERATION, "0")
        return self.model.get_secret(id=secret_id)

    def _request_database(self) -> None:
        configured_name = cast(str, self.config["database-name"])
        relations = self.model.relations["database"]
        logger.info(
            "database_request relation_ids=%s configured_name_present=%s",
            [relation.id for relation in relations],
            bool(configured_name),
        )
        database_name = validate_database_name(configured_name)
        peer = self.model.get_relation(PEERS)
        if self.unit.is_leader():
            requested_names = [relation.data[self.app].get("database") for relation in relations]
        else:
            # Followers cannot read the local application's non-peer relation data.
            requested_names = (
                [peer.data[self.app].get("database-name")] if peer and relations else []
            )
        if any(requested and requested != database_name for requested in requested_names):
            logger.info("database_request decision=reject reason=would_retarget_relation")
            raise ConfigurationError(
                "database-name cannot change while database is related; "
                "restore the previous value and plan any database move separately"
            )
        if not self.unit.is_leader():
            logger.info("database_request decision=skip_publish reason=not_leader")
            return
        if peer:
            if relations:
                peer.data[self.app]["database-name"] = database_name
            else:
                peer.data[self.app].pop("database-name", None)
        logger.info(
            "database_request existing_name_count=%d", sum(bool(name) for name in requested_names)
        )
        for relation in relations:
            # Also initialise a relation that was created before this unit became leader.
            logger.info("database_request decision=publish relation_id=%d", relation.id)
            # Keep the v0 wire contract: providers may not support v1's requests envelope.
            relation.data[self.app].update(
                {
                    "database": database_name,
                    "requested-secrets": json.dumps(DATABASE_SECRET_FIELDS),
                }
            )

    def _database_data(self, relation: ops.Relation) -> dict[str, str]:
        if relation.app is None:
            return {}
        repository = OpsRelationRepository(self.model, relation, relation.app)
        data = repository.get_fields(
            "username", "password", "endpoints", "database", "tls", "tls-ca"
        )
        for group, fields in (("user", ("username", "password")), ("tls", ("tls", "tls-ca"))):
            uri = repository.get_field(f"secret-{group}")
            if not uri:
                continue
            secret = repository.get_secret(SecretGroup(group), uri)
            if not secret:
                raise ops.SecretNotFoundError("Database relation secret is unavailable")
            content = secret.get_content()
            for field in fields:
                data.pop(field, None)
                if field in content:
                    data[field] = content[field]
        return data

    def _configuration(self) -> tuple[dict[str, str], str | None, ops.StatusBase | None]:
        database_name = validate_database_name(cast(str, self.config["database-name"]))
        url = cast(str, self.config["snap-store-url"])
        logger.info(
            "workload_config snap_store_url_present=%s rust_log_present=%s",
            bool(url),
            bool(cast(str, self.config["rust-log"]).strip()),
        )
        try:
            parsed = urlsplit(url)
            _ = parsed.port
        except ValueError:
            raise ConfigurationError("snap-store-url has an invalid host or port") from None
        if (
            parsed.scheme not in {"http", "https"}
            or not parsed.hostname
            or parsed.username is not None
            or parsed.password is not None
            or parsed.query
            or parsed.fragment
            or not parsed.path.endswith("/")
            or any(char.isspace() for char in url)
        ):
            raise ConfigurationError(
                "snap-store-url must be an absolute HTTP(S) base URL ending in /"
            )
        rust_log = cast(str, self.config["rust-log"]).strip()
        if not rust_log or "\n" in rust_log or "\r" in rust_log:
            raise ConfigurationError("rust-log must be a non-empty, single-line Rust EnvFilter")
        secret = self._jwt_secret()
        if not secret:
            return (
                {},
                None,
                ops.WaitingStatus("Waiting for leader to publish the shared JWT secret"),
            )
        # Every unit owns this application secret. peek retrieves the latest revision
        # without --refresh (Juju rejects --refresh for owners, including peer units).
        jwt = secret.peek_content().get("jwt-secret")
        logger.info("jwt signing_key_present=%s", bool(jwt))
        if not jwt:
            raise ConfigurationError(
                "Shared JWT secret has no jwt-secret value; restore the secret"
            )
        relations = self.model.relations["database"]
        if not relations:
            return (
                {},
                None,
                ops.BlockedStatus("Relate database to a compatible postgresql_client provider"),
            )
        if len(relations) != 1:
            raise ConfigurationError("Exactly one database relation is supported")
        peer = self.model.get_relation(PEERS)
        if not self.unit.is_leader() and (not peer or not peer.data[self.app].get("database-name")):
            return {}, None, ops.WaitingStatus("Waiting for leader to confirm database-name")
        data = self._database_data(relations[0])
        logger.info(
            "database_data relation_id=%d username_present=%s password_present=%s "
            "endpoints_present=%s database_present=%s tls_flag_present=%s tls_ca_present=%s",
            relations[0].id,
            *(
                bool(data.get(key))
                for key in ("username", "password", "endpoints", "database", "tls", "tls-ca")
            ),
        )
        if not all(data.get(key) for key in ("username", "password", "endpoints")):
            return (
                {},
                None,
                ops.WaitingStatus("Waiting for database credentials and primary endpoint"),
            )
        uri, ca = postgres_uri(data, database_name)
        # Juju exposes proxy settings to hooks; the Pebble workload needs the standard names.
        proxy_environment = {
            name: value
            for name in ("HTTP_PROXY", "HTTPS_PROXY", "NO_PROXY")
            if (value := os.environ.get(f"JUJU_CHARM_{name}"))
        }
        return (
            {
                "APP_HOST": "0.0.0.0",
                "APP_PORT": str(PORT),
                "APP_POSTGRES_URI": uri,
                "APP_JWT_SECRET": jwt,
                "APP_SNAPCRAFT_IO_URI": url,
                "RUST_LOG": rust_log,
                "RUST_BACKTRACE": "1" if self.config["rust-backtrace"] else "0",
                **proxy_environment,
            },
            ca,
            None,
        )

    @staticmethod
    def _layer(environment: dict[str, str] | None = None) -> pebble.Layer:
        enabled = environment is not None
        return pebble.Layer(
            {
                "summary": "Ratings service",
                "services": {
                    SERVICE: {
                        "override": "replace",
                        "command": "/bin/ratings",
                        "startup": "enabled" if enabled else "disabled",
                        "environment": environment or {},
                        "on-failure": "restart" if enabled else "ignore",
                        "backoff-delay": "5s",
                        # Match Pebble's Go duration serialization for plan comparison.
                        "backoff-limit": "1m0s",
                    }
                },
                "checks": {
                    READY_CHECK: {
                        "override": "replace",
                        "level": "ready",
                        "startup": "enabled" if enabled else "disabled",
                        "period": "5s",
                        "timeout": "2s",
                        "threshold": 1,
                        "tcp": {"host": "127.0.0.1", "port": PORT},
                    }
                },
            }
        )

    def _quiesce(self, status: ops.StatusBase) -> None:
        logger.info(
            "workload decision=quiesce target_status=%s reason=%s", status.name, status.message
        )
        self.unit.set_ports()
        if not self.container.can_connect():
            logger.info("workload decision=wait_to_stop reason=pebble_unavailable")
            self.unit.status = ops.WaitingStatus(
                "Waiting for Pebble to stop an unconfigured workload"
            )
            return
        plan = self.container.get_plan()
        if SERVICE in plan.services:
            self.container.stop(SERVICE)
        if READY_CHECK in plan.checks:
            self.container.stop_checks(READY_CHECK)
        # Override the image's startup-enabled service and erase stale environment.
        self.container.add_layer(SERVICE, self._layer(), combine=True)
        self.container.remove_path(CA_PATH, recursive=True)
        self.unit.status = status

    def _reconcile(
        self,
        *,
        unavailable: ops.StatusBase | None = None,
        refresh_secret: ops.Secret | None = None,
        removed_ingress_id: int | None = None,
    ) -> None:
        ingress_status = self._configure_ingress(removed_ingress_id)
        self._reconcile_workload(unavailable=unavailable, refresh_secret=refresh_secret)
        # Ingress configuration is independent of backend health and process config.
        # In particular, a bad hostname must not stop an otherwise healthy backend.
        if ingress_status is not None and unavailable is None:
            self.unit.status = ingress_status
        status = self.unit.status
        logger.info("reconcile result=%s reason=%s", status.name, status.message)

    def _reconcile_workload(
        self,
        *,
        unavailable: ops.StatusBase | None = None,
        refresh_secret: ops.Secret | None = None,
    ) -> None:
        try:
            if unavailable is not None:
                self._quiesce(unavailable)
                return
            try:
                if refresh_secret is not None:
                    logger.info("database_secret decision=refresh")
                    refresh_secret.get_content(refresh=True)
                self._request_database()
                environment, ca, status = self._configuration()
            except ConfigurationError as exc:
                self._quiesce(ops.BlockedStatus(str(exc)))
                return
            except ops.SecretNotFoundError:
                self._quiesce(
                    ops.WaitingStatus("Waiting for Juju secret availability; restore if removed")
                )
                return
            except ops.ModelError as exc:
                if not any(
                    text in str(exc).lower() for text in ("permission denied", "not the leader")
                ):
                    raise
                self._quiesce(
                    ops.WaitingStatus("Waiting for secret access or Juju leadership to settle")
                )
                return
            if status is not None:
                self._quiesce(status)
                return
            if not self.container.can_connect():
                self.unit.set_ports()
                self.unit.status = ops.WaitingStatus("Waiting for Ratings Pebble container")
                return
            layer = self._layer(environment)
            plan = self.container.get_plan()
            changed = plan.services.get(SERVICE) != layer.services[SERVICE]
            ca_changed = False
            if ca:
                try:
                    old_ca = self.container.pull(CA_PATH).read()
                except pebble.PathError as exc:
                    if exc.kind != "not-found":
                        raise
                    old_ca = None
                if old_ca != ca:
                    # A CA change must restart SQLx even if the URI path is unchanged.
                    ca_changed = True
                    self.container.push(CA_PATH, ca, make_dirs=True, permissions=0o644)
            else:
                self.container.remove_path(CA_PATH, recursive=True)
            logger.info(
                "workload decision=replan existing_service=%s service_config_changed=%s "
                "tls_ca_present=%s tls_ca_changed=%s",
                SERVICE in plan.services,
                changed,
                bool(ca),
                ca_changed,
            )
            changed = changed or ca_changed
            restarting = changed or (
                SERVICE in plan.services and not self.container.get_service(SERVICE).is_running()
            )
            logger.info("workload restart_required=%s", restarting)
            if changed and SERVICE in plan.services:
                self.container.stop(SERVICE)
            if restarting and READY_CHECK in plan.checks:
                # A previous process's successful check must not make a new
                # process Active before the new listener is ready.
                self.container.stop_checks(READY_CHECK)
            self.container.add_layer(SERVICE, layer, combine=True)
            # Replan on every reconciliation, including recovery after a failed start.
            self.container.replan()
            self.unit.set_ports(PORT)
            self._health_status()
        except pebble.ConnectionError:
            logger.warning("workload decision=retry reason=pebble_unavailable")
            self.unit.set_ports()
            self.unit.status = ops.WaitingStatus("Pebble unavailable; will retry on the next hook")
        except (pebble.ChangeError, pebble.TimeoutError) as exc:
            # Pebble task logs can contain workload output and secrets: log only the type.
            logger.warning("workload decision=block reason=%s", type(exc).__name__)
            self.unit.set_ports()
            self.unit.status = ops.BlockedStatus(
                "Ratings Pebble operation failed; inspect workload logs"
            )

    def _health_status(self) -> None:
        services = self.container.get_services(SERVICE)
        if SERVICE not in services or not services[SERVICE].is_running():
            self.unit.status = ops.WaitingStatus("Waiting for Ratings service to run")
            return
        checks = self.container.get_checks(READY_CHECK)
        check = checks.get(READY_CHECK)
        logger.info(
            "readiness check_present=%s check_up=%s check_has_succeeded=%s",
            check is not None,
            bool(check and check.status == pebble.CheckStatus.UP),
            bool(check and check.successes),
        )
        if not check or check.status != pebble.CheckStatus.UP:
            self.unit.status = ops.WaitingStatus("Waiting for Ratings TCP readiness on port 8080")
            return
        if check.successes in (0, None):
            # A new check starts UP before its first success, without a recovery
            # event when it first succeeds. Confirm the shared-pod listener now
            # rather than waiting for update-status or trusting an untested check.
            logger.info("readiness decision=probe_listener port=%d", PORT)
            try:
                with socket.create_connection(("127.0.0.1", PORT), timeout=2):
                    pass
            except OSError:
                self.unit.status = ops.WaitingStatus(
                    "Waiting for Ratings TCP readiness on port 8080"
                )
                return
        self.unit.status = ops.ActiveStatus()

    def _on_reconcile(self, event: ops.EventBase) -> None:
        self._log_hook(event)
        self._reconcile()

    def _on_ingress_broken(self, event: ops.RelationBrokenEvent) -> None:
        self._log_hook(event)
        # The relation can still be listed during this hook, but must not be written.
        self._reconcile(removed_ingress_id=event.relation.id)

    def _on_database_broken(self, event: ops.RelationBrokenEvent) -> None:
        self._log_hook(event)
        # Relation data is no longer usable during relation-broken; do not fetch it.
        self._reconcile(
            unavailable=ops.BlockedStatus(
                "Relate database to a compatible postgresql_client provider"
            )
        )

    def _on_peer_broken(self, event: ops.RelationBrokenEvent) -> None:
        self._log_hook(event)
        self._reconcile(unavailable=ops.WaitingStatus("Waiting for Ratings peer relation"))

    def _on_stop(self, event: ops.StopEvent) -> None:
        self._log_hook(event)
        self._reconcile(unavailable=ops.MaintenanceStatus("Ratings stopped"))

    def _on_check(self, event: ops.PebbleCheckEvent) -> None:
        self._log_hook(event)
        if event.info.name == READY_CHECK:
            logger.info("pebble_check decision=reconcile reason=ratings_readiness")
            self._reconcile()
        else:
            logger.info("pebble_check decision=ignore reason=not_ratings_readiness")

    def _on_secret_changed(self, event: ops.SecretChangedEvent) -> None:
        self._log_hook(event)
        peer = self.model.get_relation(PEERS)
        if peer and event.secret.id == peer.data[self.app].get(JWT_ID):
            logger.info("secret_changed decision=reconcile source=jwt")
            self._reconcile()
            return
        # The charm owns reconciliation for the legacy PostgreSQL wire contract.
        # Refresh only a secret referenced by this database relation, then read through
        # the official data accessor. No credentials are copied into peer databags.
        for relation in self.model.relations["database"]:
            if not relation.app:
                continue
            if any(
                event.secret.id == value
                for key, value in relation.data[relation.app].items()
                if key.startswith("secret-")
            ):
                logger.info(
                    "secret_changed decision=reconcile source=database relation_id=%d", relation.id
                )
                self._reconcile(refresh_secret=event.secret)
                return
        logger.info("secret_changed decision=ignore reason=unreferenced")

    def _on_rotate_jwt(self, event: ops.ActionEvent) -> None:
        self._log_hook(event)
        if not self.unit.is_leader():
            logger.info("jwt_rotation decision=reject reason=not_leader")
            event.fail("Run rotate-jwt-secret on the leader unit")
            return
        peer = self.model.get_relation(PEERS)
        if not peer:
            logger.info("jwt_rotation decision=reject reason=no_peer_relation")
            event.fail("The Ratings peer relation is not available")
            return
        try:
            secret = self._jwt_secret()
            if secret is None:
                logger.info("jwt_rotation decision=reject reason=no_peer_relation")
                event.fail("The Ratings peer relation is not available")
                return
            secret.set_content(
                {"jwt-secret": base64.b64encode(secrets.token_bytes(48)).decode("ascii")}
            )
        except ops.SecretNotFoundError:
            logger.info("jwt_rotation decision=reject reason=secret_unavailable")
            event.fail("Shared JWT secret is unavailable; restore it before rotating")
            return
        # Secret owners do not receive secret-changed. Explicit peer churn makes
        # followers reload the latest revision; the leader reconciles immediately.
        peer.data[self.app][JWT_GENERATION] = secrets.token_hex(16)
        logger.info("jwt_rotation decision=publish_and_reconcile peer_relation_id=%d", peer.id)
        self._reconcile()
        event.set_results({"rotated": True})


if __name__ == "__main__":
    ops.main(RatingsCharm)
