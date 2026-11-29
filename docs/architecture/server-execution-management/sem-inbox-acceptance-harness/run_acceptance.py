#!/usr/bin/env python3
"""SEM Callback Inbox acceptance harness — real PostgreSQL, two connections.

TEST-ONLY. Creates an ephemeral database, applies fixture_schema.sql
(candidate §14 DDL + mirrored baseline constraints), executes the INBOX/BIND/
UNBOUND acceptance scenarios with independent connections and explicit
barriers, then drops the database.

This harness validates the candidate DDL and transaction algorithm from
docs/architecture/server-execution-management/sem-callback-inbox-ddl-and-
concurrency-design.md. It is NOT the production adapter, NOT an ai-pm
migration, and NOT bilateral live HTTP integration.

Usage:
    python run_acceptance.py [--dsn postgres://aipm:aipm@127.0.0.1:16433/postgres]
"""
from __future__ import annotations

import argparse
import copy
import json
import sys
import threading
import time
import uuid
from dataclasses import dataclass
from typing import Any, Callable, Optional

import psycopg2
from psycopg2 import errors as pg_errors

TENANT = str(uuid.uuid4())
PROJECT = str(uuid.uuid4())
TASK = str(uuid.uuid4())
SEM_PRINCIPAL = str(uuid.uuid4())
RUNNER = "55555555-5555-4555-8555-555555555555"
SUPERVISOR = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa"
BOOT = "boot-01"
DELIVERY = "77777777-7777-4777-8777-777777777777"
UUID_RE = "^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$"


def jcs(value: Any) -> bytes:
    """RFC 8785 canonicalization for the ASCII/integer subset used here."""
    if isinstance(value, dict):
        body = ",".join(
            json.dumps(k, ensure_ascii=False) + ":" + jcs(v).decode("utf-8")
            for k, v in sorted(value.items(), key=lambda kv: kv[0])
        )
        return ("{" + body + "}").encode("utf-8")
    if isinstance(value, list):
        return ("[" + ",".join(jcs(v).decode("utf-8") for v in value) + "]").encode("utf-8")
    return json.dumps(value, ensure_ascii=False, separators=(",", ":")).encode("utf-8")


def sha256_hex(value: Any) -> str:
    import hashlib

    return hashlib.sha256(jcs(value)).hexdigest()


def reject_duplicate_members(pairs):
    seen = set()
    for key, _ in pairs:
        if key in seen:
            raise ValueError(f"duplicate JSON member: {key}")
        seen.add(key)
    return dict(pairs)


def parse_strict(body: str) -> Any:
    return json.loads(body, object_pairs_hook=reject_duplicate_members)


def envelope(
    event_type: str,
    execution_id: str,
    sequence: int,
    payload: dict,
    *,
    event_id: Optional[str] = None,
    occurred_at: str = "2026-11-28T12:00:00Z",
    schema_version: int = 1,
) -> dict:
    return {
        "event_id": event_id or str(uuid.uuid4()),
        "event_type": event_type,
        "schema_version": schema_version,
        "occurred_at": occurred_at,
        "execution_id": execution_id,
        "execution_event_sequence": sequence,
        "payload": payload,
    }


def binding_payload(epoch: int, *, runner=RUNNER, key_version=1, boot=BOOT, supervisor=SUPERVISOR, delivery=DELIVERY) -> dict:
    return {
        "binding_epoch": epoch,
        "runner": {
            "runner_id": runner,
            "runner_key_version": key_version,
            "boot_id": boot,
            "supervisor_instance_id": supervisor,
        },
        "delivery_id": delivery,
        "reserved_capacity": {"cpu_millicores": 1000, "memory_bytes": 1073741824, "workspace_bytes": 1073741824},
        "established_at": "2026-11-28T12:00:00Z",
    }


def binding_runner_tuple(payload: dict) -> tuple:
    """binding_established nests the tuple under payload.runner; the other four
    binding-scoped event types carry the identity at the payload top level."""
    if "runner" in payload:
        runner = payload["runner"]
        return (
            runner["runner_id"],
            runner["runner_key_version"],
            runner["boot_id"],
            runner["supervisor_instance_id"],
            payload["delivery_id"],
        )
    return (
        payload["runner_id"],
        payload["runner_key_version"],
        payload["boot_id"],
        payload["supervisor_instance_id"],
        None,
    )


def unbound_payload(release_id: str, fence_id: str) -> dict:
    return {
        "release_id": release_id,
        "dispatch_fence_id": fence_id,
        "disposition": "released_unbound",
        "applied_at": "2026-11-28T12:00:00Z",
    }


class Rejected(Exception):
    """Application-level rejection: 404/409/422 semantics; no writes."""

    def __init__(self, code: str, detail: str = ""):
        super().__init__(f"{code}: {detail}")
        self.code = code


class IntegrityFailure(Exception):
    """Generic integrity failure: rollback, never ACK."""


class SemStreamError(Exception):
    """Refusal by the SEM-side append path (protocol §7.3 R2-P1-FIX4):
    pre-append validation failure (case A) or a stream-sequence conflict on an
    already-appended position (case B guard). Raised by the TEST MODEL below,
    not by any production component."""


class SemStream:
    """TEST MODEL of one execution's SEM durable event stream (protocol §7.3
    R2-P1-FIX4, §13.8). It records what a CONFORMANT SEM has appended, runs
    the §7.3 pre-append validation BEFORE any sequence is allocated, and
    enforces single-assignment sequence identity so the harness can assert
    sequence retention and envelope immutability.

    This is a test model, NOT the production sequencer: it proves the model's
    rules and the AI-PM contract exercised around them, and claims nothing
    about a production SEM implementation (the operator-resolution runtime is
    a D-03 runtime item, NOT IMPLEMENTED)."""

    def __init__(self) -> None:
        self._events: list[dict] = []  # deep copies of appended envelopes

    @property
    def length(self) -> int:
        return len(self._events)

    def event_at(self, sequence: int) -> Optional[dict]:
        """Byte-identical copy of the durable envelope at `sequence`."""
        if not 1 <= sequence <= len(self._events):
            return None
        return copy.deepcopy(self._events[sequence - 1])

    def current_epoch(self) -> Optional[int]:
        for e in reversed(self._events):
            if e["event_type"] == "execution.binding_established":
                return e["payload"]["binding_epoch"]
        return None

    def started_sequence(self, epoch: int) -> Optional[int]:
        for e in self._events:
            if (
                e["event_type"] == "harness.process_observed"
                and e["payload"].get("observation") == "started"
                and e["payload"].get("binding_epoch") == epoch
            ):
                return e["execution_event_sequence"]
        return None

    def append(self, event: dict) -> dict:
        """Stream-level append rules only: FIFO sequence, single-assignment
        (one event per sequence, never overwritten), appended envelopes are
        never rewritten. Returns a deep copy of what became durable."""
        expected = len(self._events) + 1
        if event["execution_event_sequence"] != expected:
            raise SemStreamError(
                f"STREAM_SEQUENCE_TAKEN_OR_SKIPPED: got {event['execution_event_sequence']},"
                f" the stream expects {expected}; an appended sequence is never re-allocated"
            )
        if any(e["event_id"] == event["event_id"] for e in self._events):
            raise SemStreamError("STREAM_EVENT_ID_ALREADY_APPENDED")
        stored = copy.deepcopy(event)
        self._events.append(stored)
        return copy.deepcopy(stored)

    def append_resolution(self, event: dict, *, ai_pm_ack_through: int) -> dict:
        """§7.3 R2-P1-FIX4 pre-append validation for a resolution event
        (case A): every check below is locally decidable by SEM, and a failure
        means NO durable event and NO sequence allocation. Only after all
        checks pass is the sequence allocated by the first (and only) append."""
        p = event["payload"]
        # D-03 record completeness + disposition/event-type agreement
        if p.get("disposition") not in ("host_physically_isolated", "inspection_inconclusive"):
            raise SemStreamError(f"RESOLUTION_PRECHECK_FAILED: disposition {p.get('disposition')!r} is not a D-03 value")
        for field in ("resolution_id", "launch_id", "containment_id", "reason"):
            if not isinstance(p.get(field), str) or not p[field]:
                raise SemStreamError(
                    f"RESOLUTION_PRECHECK_FAILED: {field} must be a non-empty copy of the D-03 record"
                )
        if not isinstance(p.get("binding_epoch"), int) or isinstance(p.get("binding_epoch"), bool) or p["binding_epoch"] < 1:
            raise SemStreamError("RESOLUTION_PRECHECK_FAILED: binding_epoch must be a positive integer")
        # binding_epoch must match the execution's current binding in the stream
        epoch = self.current_epoch()
        if p["binding_epoch"] != epoch:
            raise SemStreamError(
                f"RESOLUTION_PRECHECK_FAILED: epoch {p['binding_epoch']} != current binding {epoch}"
            )
        # scheme A: host_physically_isolated requires the started observation
        # to exist in the stream and be ACK-contiguous (AI-PM cursor at/beyond it)
        started = self.started_sequence(p["binding_epoch"])
        if started is None:
            raise SemStreamError(
                f"RESOLUTION_PRECHECK_FAILED: no durable started observation for epoch {p['binding_epoch']}"
            )
        if p["disposition"] == "host_physically_isolated" and ai_pm_ack_through < started:
            raise SemStreamError(
                f"RESOLUTION_PRECHECK_FAILED: started at sequence {started} is not ACK-contiguous"
                f" (AI-PM has ACKed through {ai_pm_ack_through})"
            )
        return self.append(event)


@dataclass
class Ctx:
    conn: psycopg2.extensions.connection
    cur: psycopg2.extensions.cursor
    execution_id: str


def fetch_projection(cur, execution_id: str) -> Optional[dict]:
    cur.execute(
        "SELECT dispatch_state, binding_epoch, runner_id, runner_key_version, boot_id,"
        " supervisor_instance_id, delivery_id, launch_id, containment_id, stop_fence_id, process_exit_evidence_id,"
        " host_isolation_disposition_id, dispatch_fence_id, binding_event_id, binding_event_sequence,"
        " last_event_id, last_event_sequence, updated_at"
        " FROM delivery.task_run_sem_execution WHERE task_run_id = %s",
        (execution_id,),
    )
    row = cur.fetchone()
    if row is None:
        return None
    cols = [
        "dispatch_state", "binding_epoch", "runner_id", "runner_key_version", "boot_id",
        "supervisor_instance_id", "delivery_id", "launch_id", "containment_id", "stop_fence_id", "process_exit_evidence_id",
        "host_isolation_disposition_id", "dispatch_fence_id", "binding_event_id",
        "binding_event_sequence", "last_event_id", "last_event_sequence", "updated_at",
    ]
    return dict(zip(cols, row))


def projection_row_for_update(cur, execution_id: str) -> Optional[dict]:
    cur.execute(
        "SELECT task_run_id FROM delivery.task_run_sem_execution WHERE task_run_id = %s FOR UPDATE",
        (execution_id,),
    )
    if cur.fetchone() is None:
        return None
    return fetch_projection(cur, execution_id)


def validate_binding_tuple(proj: dict, payload: dict, event: dict) -> None:
    """§5 step 2 / §14.2: compare the event's binding identity against the
    current accepted binding. Only events whose binding identity matches the
    projected binding may apply. delivery_id participates only when the event
    carries it (binding_established)."""
    incoming = binding_runner_tuple(payload)
    fields = ["runner_id", "runner_key_version", "boot_id", "supervisor_instance_id"]
    if "delivery_id" in payload:
        fields.append("delivery_id")
    incoming = incoming[: len(fields)]
    current = tuple(proj[f] for f in fields)
    if incoming != current:
        raise Rejected("BINDING_IDENTITY_MISMATCH", f"incoming tuple {incoming} != current {current}")
    if payload["binding_epoch"] != proj["binding_epoch"]:
        raise Rejected("STALE_BINDING_EPOCH", f"event epoch {payload['binding_epoch']} != projection {proj['binding_epoch']}")


def apply_binding_established(ctx: Ctx, event: dict) -> None:
    payload = event["payload"]
    epoch = payload["binding_epoch"]
    if epoch < 1:
        raise Rejected("INVALID_EPOCH", "binding_epoch >= 1 required")
    proj = projection_row_for_update(ctx.cur, ctx.execution_id)
    if proj is None:
        # case 1: first bind creating the row directly
        if epoch != 1:
            raise Rejected("FIRST_BIND_EPOCH_MUST_BE_1", f"got {epoch}")
        runner = payload["runner"]
        ctx.cur.execute(
            "INSERT INTO delivery.task_run_sem_execution"
            " (task_run_id, tenant_id, project_id, dispatch_state, binding_epoch, runner_id,"
            "  runner_key_version, boot_id, supervisor_instance_id, delivery_id,"
            "  binding_event_id, binding_event_sequence, last_event_id, last_event_sequence,"
            "  first_bound_at, updated_at)"
            " VALUES (%s,%s,%s,'bound',%s,%s,%s,%s,%s,%s,%s,%s,%s,%s,now(),now())",
            (
                ctx.execution_id, TENANT, PROJECT, epoch,
                runner["runner_id"], runner["runner_key_version"], runner["boot_id"],
                runner["supervisor_instance_id"], payload["delivery_id"],
                event["event_id"], event["execution_event_sequence"],
                event["event_id"], event["execution_event_sequence"],
            ),
        )
        return
    if proj["dispatch_state"] == "eligible":
        # case 1 via the eventless eligible state (dispatch path created the row):
        # transition to bound; the first binding must be epoch 1 and the first real
        # SEM event becomes last_event (R2-03: never a fabricated id).
        if epoch != 1:
            raise Rejected("FIRST_BIND_EPOCH_MUST_BE_1", f"eligible row cannot take epoch {epoch} as its first binding")
        runner = payload["runner"]
        ctx.cur.execute(
            "UPDATE delivery.task_run_sem_execution SET"
            " dispatch_state='bound', binding_epoch=%s, runner_id=%s, runner_key_version=%s,"
            " boot_id=%s, supervisor_instance_id=%s, delivery_id=%s,"
            " binding_event_id=%s, binding_event_sequence=%s,"
            " last_event_id=%s, last_event_sequence=%s,"
            " first_bound_at=now(), updated_at=now()"
            " WHERE task_run_id=%s AND dispatch_state='eligible'",
            (
                epoch, runner["runner_id"], runner["runner_key_version"], runner["boot_id"],
                runner["supervisor_instance_id"], payload["delivery_id"],
                event["event_id"], event["execution_event_sequence"],
                event["event_id"], event["execution_event_sequence"],
                ctx.execution_id,
            ),
        )
        return
    # existing binding
    if proj["dispatch_state"] == "released_unbound":
        # INBOX-53 / UNBOUND-04: tombstone is permanent
        raise Rejected("EXECUTION_RELEASED_UNBOUND", "later binding after released_unbound tombstone")
    if proj["dispatch_state"] in ("uncertain",):
        # case 7: uncertain blocks rebind
        raise Rejected("PRIOR_BINDING_UNCERTAIN", "rebind forbidden while prior binding uncertain")
    if epoch == proj["binding_epoch"]:
        # case 3: same epoch must be the exact same tuple
        validate_binding_tuple(proj, payload, event)
        raise Rejected("DUPLICATE_SEQUENCE_OWNED", "same epoch re-delivered under a new event id")
    if epoch < proj["binding_epoch"]:
        # case 4: stale
        raise Rejected("STALE_BINDING_EPOCH", f"event epoch {epoch} < projection {proj['binding_epoch']}")
    # case 5/6/8/9: higher epoch requires positive release proof or isolation
    if proj["dispatch_state"] == "released":
        if proj["process_exit_evidence_id"] is None and proj["stop_fence_id"] is None:
            raise IntegrityFailure("released projection without evidence")
        _rebind(ctx, event, proj)
        return
    if proj["dispatch_state"] == "host_isolated":
        if proj["host_isolation_disposition_id"] is None:
            raise IntegrityFailure("host_isolated without disposition")
        _rebind(ctx, event, proj)
        return
    raise Rejected(
        "REBIND_NOT_AUTHORIZED",
        f"prior state {proj['dispatch_state']} provides no positive release/isolation proof",
    )


def _rebind(ctx: Ctx, event: dict, proj: dict) -> None:
    payload = event["payload"]
    runner = payload["runner"]
    if payload["binding_epoch"] <= proj["binding_epoch"]:
        raise Rejected("STALE_BINDING_EPOCH", "rebind epoch must be strictly greater")
    ctx.cur.execute(
        "UPDATE delivery.task_run_sem_execution SET"
        " dispatch_state='bound', binding_epoch=%s, runner_id=%s, runner_key_version=%s,"
        " boot_id=%s, supervisor_instance_id=%s, delivery_id=%s,"
        " launch_id=NULL, containment_id=NULL, process_start_identity=NULL, systemd_invocation_id=NULL,"
        " stop_fence_id=NULL, process_exit_evidence_id=NULL, host_isolation_disposition_id=NULL,"
        " binding_event_id=%s, binding_event_sequence=%s, last_event_id=%s, last_event_sequence=%s,"
        " first_bound_at=now(), released_at=NULL, updated_at=now()"
        " WHERE task_run_id=%s",
        (
            payload["binding_epoch"], runner["runner_id"], runner["runner_key_version"],
            runner["boot_id"], runner["supervisor_instance_id"], payload["delivery_id"],
            event["event_id"], event["execution_event_sequence"],
            event["event_id"], event["execution_event_sequence"],
            ctx.execution_id,
        ),
    )


def apply_infrastructure_uncertain(ctx: Ctx, event: dict) -> None:
    payload = event["payload"]
    if payload.get("reservation_retained") is not True:
        raise Rejected("UNCERTAIN_MUST_RETAIN_RESERVATION", "reservation_retained must be true")
    proj = projection_row_for_update(ctx.cur, ctx.execution_id)
    if proj is None:
        raise Rejected("NO_BINDING_FOR_UNCERTAINTY", "uncertainty requires an existing binding")
    validate_binding_tuple(proj, payload, event)
    if proj["dispatch_state"] in ("released", "released_unbound"):
        raise Rejected("UNCERTAINTY_AFTER_TERMINAL", "cannot uncertaintify a terminal state")
    ctx.cur.execute(
        "UPDATE delivery.task_run_sem_execution SET dispatch_state='uncertain',"
        " last_event_id=%s, last_event_sequence=%s, updated_at=now()"
        " WHERE task_run_id=%s",
        (event["event_id"], event["execution_event_sequence"], ctx.execution_id),
    )


def apply_release_status(ctx: Ctx, event: dict) -> None:
    payload = event["payload"]
    state = payload["release_state"]
    proj = projection_row_for_update(ctx.cur, ctx.execution_id)
    if proj is None or proj["dispatch_state"] in ("eligible", "released_unbound"):
        raise Rejected("RELEASE_WITHOUT_BINDING", "release_status requires a bound execution")
    validate_binding_tuple(proj, payload, event)
    fence = payload.get("stop_fence_id")
    exit_ev = payload.get("process_exit_evidence_id")
    new_state = proj["dispatch_state"]
    if state == "requested":
        new_state = "release_pending"
    elif state == "stop_fenced":
        if not fence:
            raise Rejected("STOP_FENCE_ID_REQUIRED", "post-fence state requires stop_fence_id")
        new_state = "release_pending"
    elif state == "process_exited":
        if not exit_ev:
            raise Rejected("EXIT_EVIDENCE_REQUIRED", "process_exited requires process_exit_evidence_id")
        new_state = "release_pending"
    elif state == "released":
        if not (exit_ev or fence):
            raise Rejected("RELEASE_PROOF_REQUIRED", "released requires exit evidence or stop-fence proof")
        new_state = "released"
    elif state in ("release_uncertain", "cleanup_failed"):
        new_state = "uncertain"
    elif state == "stale_rejected":
        pass  # observation only
    else:
        raise Rejected("UNKNOWN_RELEASE_STATE", state)
    ctx.cur.execute(
        "UPDATE delivery.task_run_sem_execution SET"
        " dispatch_state=%s,"
        " stop_fence_id=COALESCE(%s, stop_fence_id),"
        " process_exit_evidence_id=COALESCE(%s, process_exit_evidence_id),"
        " last_event_id=%s, last_event_sequence=%s,"
        " released_at=CASE WHEN %s='released' THEN now() ELSE released_at END,"
        " updated_at=now()"
        " WHERE task_run_id=%s",
        (new_state, fence, exit_ev, event["event_id"], event["execution_event_sequence"], new_state, ctx.execution_id),
    )


def apply_process_observed(ctx: Ctx, event: dict) -> None:
    payload = event["payload"]
    proj = projection_row_for_update(ctx.cur, ctx.execution_id)
    if proj is None:
        raise Rejected("PROCESS_OBSERVATION_WITHOUT_BINDING", "process observation requires a binding")
    validate_binding_tuple(proj, payload, event)
    observation = payload["observation"]
    if observation == "started":
        # Protocol shape (platform-sem-v1.schema.yaml ProcessObservedPayload):
        # launch_id/containment_id ride at the payload top level; process_identity
        # carries pid/process_start_identity/cgroup_path/systemd_invocation_id.
        ident = payload["process_identity"]
        launch = payload["launch_id"]
        containment = payload["containment_id"]
        if proj["launch_id"] is not None and launch != str(proj["launch_id"]):
            raise Rejected("PROCESS_IDENTITY_REWRITE", "process identity is immutable within one binding epoch")
        ctx.cur.execute(
            "UPDATE delivery.task_run_sem_execution SET launch_id=%s, containment_id=%s,"
            " process_start_identity=%s, systemd_invocation_id=%s,"
            " last_event_id=%s, last_event_sequence=%s, updated_at=now()"
            " WHERE task_run_id=%s AND launch_id IS NULL",
            (
                launch, containment, ident["process_start_identity"],
                ident["systemd_invocation_id"],
                event["event_id"], event["execution_event_sequence"], ctx.execution_id,
            ),
        )
        if ctx.cur.rowcount != 1:
            raise Rejected("PROCESS_IDENTITY_REWRITE", "identity already recorded for this epoch")
    elif observation in ("exited", "exit_status_unknown"):
        evidence = payload["exit_evidence"]
        # exit facts are recorded in the observation; projection-level evidence
        # columns are set only through release_status (DDL state CHECK).
        ctx.cur.execute(
            "UPDATE delivery.task_run_sem_execution SET"
            " last_event_id=%s, last_event_sequence=%s, updated_at=now()"
            " WHERE task_run_id=%s",
            (event["event_id"], event["execution_event_sequence"], ctx.execution_id),
        )
        _ = evidence
    elif observation == "start_failed":
        ctx.cur.execute(
            "UPDATE delivery.task_run_sem_execution SET"
            " last_event_id=%s, last_event_sequence=%s, updated_at=now()"
            " WHERE task_run_id=%s",
            (event["event_id"], event["execution_event_sequence"], ctx.execution_id),
        )
    else:
        raise Rejected("UNKNOWN_OBSERVATION", observation)


def apply_unbound_release(ctx: Ctx, event: dict) -> None:
    payload = event["payload"]
    if payload.get("disposition") != "released_unbound":
        raise Rejected("BAD_TOMBSTONE_DISPOSITION", "disposition must be released_unbound")
    for banned in ("binding_epoch", "runner_id", "boot_id", "stop_fence_id", "process_exit_evidence_id"):
        if banned in payload:
            raise Rejected("TOMBSTONE_CARRIES_IDENTITY", f"sixth event must not carry {banned}")
    proj = projection_row_for_update(ctx.cur, ctx.execution_id)
    if proj is not None and proj["dispatch_state"] != "eligible":
        # INBOX-52 / UNBOUND-03: any real binding contradicts the tombstone
        raise Rejected("BINDING_ALREADY_EXISTS", "unbound release contradicts existing binding")
    if proj is None:
        ctx.cur.execute(
            "INSERT INTO delivery.task_run_sem_execution"
            " (task_run_id, tenant_id, project_id, dispatch_state, dispatch_fence_id,"
            "  last_event_id, last_event_sequence, released_at, updated_at)"
            " VALUES (%s,%s,%s,'released_unbound',%s,%s,%s,now(),now())",
            (
                ctx.execution_id, TENANT, PROJECT,
                payload["dispatch_fence_id"],
                event["event_id"], event["execution_event_sequence"],
            ),
        )
    else:
        ctx.cur.execute(
            "UPDATE delivery.task_run_sem_execution SET dispatch_state='released_unbound',"
            " dispatch_fence_id=%s, last_event_id=%s, last_event_sequence=%s,"
            " released_at=now(), updated_at=now()"
            " WHERE task_run_id=%s",
            (payload["dispatch_fence_id"], event["event_id"], event["execution_event_sequence"], ctx.execution_id),
        )


def apply_host_isolation_resolution(ctx: Ctx, event: dict) -> None:
    """R2-05 seventh event: reference to the D-03 runner.quarantine.resolve
    resolution record. Anti-misuse: applies only on exact execution+epoch+tuple
    match. R2-P1 (D07-F01..F03): launch_id, containment_id and reason are
    mandatory non-empty copies of the D-03 resolution record for every
    disposition; an incomplete event is rejected, never ACKed, never updates
    the projection and never advances the cursor (whole-transaction rollback).
    R2-P1-FIX3: the resolution arrives only after
    the started observation per the SEM emission-order contract (scheme A);
    the only legal redelivery of an un-ACKed event is the identical canonical
    envelope. R2-P1-FIX4: a rejection NEVER has an event-level recovery — an
    appended-but-rejected event keeps its event_id/sequence/payload (nothing
    re-occupies its sequence, later events get EVENT_SEQUENCE_GAP) and a
    payload-invalid resolution should never have been appended (the §7.3
    pre-append validation refuses it before any sequence is allocated);
    business continuation is a NEW execution_id. R2-P1-FIX2 fail-closed:
    BOTH dispositions lock the projection and verify existence, a real binding
    and the exact runner tuple + binding_epoch BEFORE any branch; an
    inspection_inconclusive observation is never accepted for another
    binding. host_physically_isolated additionally requires the projection to
    already carry the recorded process identity (launch_id + containment_id)
    and exact payload equality — no skip-when-empty comparison, no default or
    inferred identity. inspection_inconclusive stays observation-only and
    never sets host_isolated. Never process-exit evidence; never a rebind
    authorization by itself."""
    payload = event["payload"]
    disposition = payload.get("disposition")
    if disposition not in ("host_physically_isolated", "inspection_inconclusive"):
        raise Rejected("BAD_RESOLUTION_DISPOSITION", str(disposition))
    for banned in ("stop_fence_id", "process_exit_evidence_id", "exit_code", "dispatch_fence_id"):
        if banned in payload:
            raise Rejected("RESOLUTION_CARRIES_PROCESS_FACTS", banned)
    for required_field in ("launch_id", "containment_id", "reason"):
        value = payload.get(required_field)
        if not isinstance(value, str) or not value:
            raise Rejected("RESOLUTION_INCOMPLETE", f"{required_field} must be a non-empty copy of the D-03 record")
    try:
        uuid.UUID(payload["launch_id"])
    except ValueError:
        raise Rejected("RESOLUTION_INCOMPLETE", "launch_id must be a UUID")
    # R2-P1-FIX2: binding-identity gate for BOTH dispositions, before the
    # observation-only branch. The DDL process-identity CHECK makes a partial
    # identity row unrepresentable, so "identity recorded" is all-or-nothing.
    proj = projection_row_for_update(ctx.cur, ctx.execution_id)
    if proj is None or proj["dispatch_state"] in ("eligible", "released_unbound"):
        raise Rejected("RESOLUTION_WITHOUT_BINDING", "resolution requires a bound execution")
    expected = (
        payload["runner_id"], payload["runner_key_version"], payload["boot_id"],
        payload["supervisor_instance_id"], payload["binding_epoch"],
    )
    current = (
        proj["runner_id"], proj["runner_key_version"], proj["boot_id"],
        proj["supervisor_instance_id"], proj["binding_epoch"],
    )
    if expected != current:
        raise Rejected("RESOLUTION_IDENTITY_MISMATCH", f"resolution {expected} != projection {current}")
    if disposition == "inspection_inconclusive":
        # observation recorded by the caller; projection state must not change
        return
    # Fail-closed identity match: the projection MUST already carry the process
    # identity recorded via harness.process_observed (started). A missing
    # identity never falls through to an acceptance.
    if proj["launch_id"] is None or not proj["containment_id"]:
        raise Rejected(
            "RESOLUTION_PROCESS_IDENTITY_UNAVAILABLE",
            "process identity not recorded for this binding; host_physically_isolated cannot be matched",
        )
    if payload["launch_id"] != str(proj["launch_id"]):
        raise Rejected("RESOLUTION_LAUNCH_MISMATCH", "listed launch differs from the recorded process identity")
    if payload["containment_id"] != proj["containment_id"]:
        raise Rejected("RESOLUTION_CONTAINMENT_MISMATCH", "listed containment differs from the recorded process identity")
    ctx.cur.execute(
        "UPDATE delivery.task_run_sem_execution SET"
        " dispatch_state='host_isolated', host_isolation_disposition_id=%s,"
        " last_event_id=%s, last_event_sequence=%s, updated_at=now()"
        " WHERE task_run_id=%s",
        (payload["resolution_id"], event["event_id"], event["execution_event_sequence"], ctx.execution_id),
    )


EVENT_HANDLERS: dict[str, Callable[[Ctx, dict], None]] = {
    "execution.binding_established": apply_binding_established,
    "execution.infrastructure_uncertain": apply_infrastructure_uncertain,
    "execution.release_status": apply_release_status,
    "harness.process_observed": apply_process_observed,
    "execution.unbound_release_applied": apply_unbound_release,
    "execution.host_isolation_resolution_applied": apply_host_isolation_resolution,
}


def receive_sem_event(conn, event: dict, *, fail_after: Optional[str] = None) -> str:
    """§13 transaction algorithm with the frozen lock order:
    Run row → execution projection → Inbox → Run observation → cursor CAS → COMMIT.
    Returns 'accepted' or 'duplicate' (the ACK disposition)."""
    body = json.dumps(event, separators=(",", ":"))
    parsed = parse_strict(body)
    event_id = parsed["event_id"]
    execution_id = parsed["execution_id"]
    sequence = parsed["execution_event_sequence"]
    cur = conn.cursor()
    ctx = Ctx(conn, cur, execution_id)

    cur.execute("BEGIN")
    try:
        # 1. lock the Run row; identity derived only from it
        cur.execute(
            "SELECT tenant_id, project_id, task_id, run_kind, lease_generation, lease_client_id,"
            " execution_event_sequence FROM delivery.task_run WHERE id = %s FOR UPDATE",
            (execution_id,),
        )
        run = cur.fetchone()
        if run is None or run[3] != "delivery":
            raise Rejected("NOT_FOUND", "unknown or non-delivery execution")
        tenant_id, project_id, task_id, _kind, lease_generation, lease_client_id, cursor_seq = run

        # 3. global Inbox event_id identity check (before sequence ownership)
        cur.execute(
            "SELECT source, event_type, idempotency_key, execution_id, execution_event_sequence,"
            " payload_hash, event_envelope_hash, tenant_id, project_id"
            " FROM integration.inbound_event WHERE id = %s",
            (event_id,),
        )
        existing = cur.fetchone()
        payload_hash = sha256_hex(parsed["payload"])
        envelope_hash = sha256_hex(parsed)
        if existing is not None:
            (e_source, e_type, e_idem, e_exec, e_seq, e_ph, e_eh, e_t, e_p) = existing
            if e_source != "sem" or e_exec != execution_id:
                raise Rejected("IDEMPOTENCY_CONFLICT", "event id owned by another execution/source")
            if (e_t, e_p) != (tenant_id, project_id):
                raise IntegrityFailure("stored scope mismatch")
            if (
                e_type == parsed["event_type"]
                and e_idem == event_id
                and e_seq == sequence
                and e_ph == payload_hash
                and e_eh == envelope_hash
            ):
                # exact duplicate: verify sequence owner resolves to this row
                cur.execute(
                    "SELECT id FROM integration.inbound_event"
                    " WHERE execution_id=%s AND execution_event_sequence=%s AND source='sem'",
                    (execution_id, sequence),
                )
                owner = cur.fetchone()
                if owner is None or owner[0] != event_id:
                    raise IntegrityFailure("duplicate sequence resolves to another row")
                if cursor_seq < sequence:
                    raise IntegrityFailure("cursor below committed sequence")
                conn.rollback()
                return "duplicate"
            raise Rejected("IDEMPOTENCY_CONFLICT", "same event id with changed canonical identity")

        # 4. sequence ownership + contiguity
        cur.execute(
            "SELECT id FROM integration.inbound_event"
            " WHERE execution_id=%s AND execution_event_sequence=%s AND source='sem'",
            (execution_id, sequence),
        )
        if cur.fetchone() is not None:
            raise Rejected("EVENT_SEQUENCE_CONFLICT", "sequence owned by another event id")
        if sequence != cursor_seq + 1:
            raise Rejected(
                "EVENT_SEQUENCE_GAP" if sequence > cursor_seq + 1 else "EVENT_SEQUENCE_CONFLICT",
                f"expected_sequence={cursor_seq + 1}",
            )

        # 2/5. projection lock/mutation (frozen lock order: after Run, before Inbox insert)
        handler = EVENT_HANDLERS.get(parsed["event_type"])
        if handler is None:
            raise Rejected("UNSUPPORTED_EVENT_TYPE", parsed["event_type"])
        runner_obj = parsed["payload"].get("runner") if isinstance(parsed["payload"].get("runner"), dict) else {}
        detail = {
            "event_id": event_id,
            "execution_event_sequence": sequence,
            "sem_event_type": parsed["event_type"],
            "schema_version": parsed["schema_version"],
            "occurred_at": parsed["occurred_at"],
            "event_envelope_hash": envelope_hash,
        }
        # binding_epoch is recorded only for the five binding-scoped events;
        # the unbound-release tombstone never carries one (2026-11-28 harness
        # finding: a fabricated 0 or a required key breaks the tombstone contract).
        binding_epoch = parsed["payload"].get("binding_epoch") or runner_obj.get("binding_epoch")
        if binding_epoch is not None:
            detail["binding_epoch"] = binding_epoch
        for key, source in (
            ("runner_id", runner_obj.get("runner_id", parsed["payload"].get("runner_id"))),
            ("runner_key_version", runner_obj.get("runner_key_version", parsed["payload"].get("runner_key_version"))),
            ("boot_id", runner_obj.get("boot_id", parsed["payload"].get("boot_id"))),
            ("supervisor_instance_id", runner_obj.get("supervisor_instance_id", parsed["payload"].get("supervisor_instance_id"))),
        ):
            if source is not None:
                detail[key] = source
        handler(ctx, parsed)

        # 5. Inbox insert
        cur.execute(
            "INSERT INTO integration.inbound_event"
            " (id, tenant_id, project_id, actor_id, source, event_type, idempotency_key,"
            "  payload, payload_hash, execution_id, execution_event_sequence, event_envelope_hash)"
            " VALUES (%s,%s,%s,%s,'sem',%s,%s,%s,%s,%s,%s,%s)"
            " ON CONFLICT DO NOTHING RETURNING id",
            (
                event_id, tenant_id, project_id, SEM_PRINCIPAL, parsed["event_type"],
                event_id, json.dumps(parsed["payload"]), payload_hash,
                execution_id, sequence, envelope_hash,
            ),
        )
        if cur.fetchone() is None:
            raise IntegrityFailure("inbox insert lost the race without a visible winner")
        if fail_after == "inbox":
            raise IntegrityFailure("injected failure after Inbox insert")

        # 6. Run observation
        cur.execute(
            "INSERT INTO delivery.task_run_event"
            " (tenant_id, project_id, task_id, run_id, client_id, event_type,"
            "  lease_generation, dedupe_tag, occurred_at, detail)"
            " VALUES (%s,%s,%s,%s,%s,'sem_infrastructure_observed',%s,%s,%s,%s)",
            (
                tenant_id, project_id, task_id, execution_id, lease_client_id,
                lease_generation, str(sequence), parsed["occurred_at"], json.dumps(detail),
            ),
        )
        if cur.rowcount != 1:
            raise IntegrityFailure("observation insert failed")
        if fail_after == "observation":
            raise IntegrityFailure("injected failure after Run observation")

        # 7. cursor CAS
        cur.execute(
            "UPDATE delivery.task_run SET execution_event_sequence=%s"
            " WHERE id=%s AND tenant_id=%s AND project_id=%s AND execution_event_sequence=%s"
            " RETURNING execution_event_sequence",
            (sequence, execution_id, tenant_id, project_id, cursor_seq),
        )
        if cur.fetchone() is None:
            raise IntegrityFailure("cursor CAS lost")
        if fail_after == "cursor":
            raise IntegrityFailure("injected failure before commit")

        conn.commit()
        return "accepted"
    except Rejected as rejected:
        conn.rollback()
        raise rejected
    except IntegrityFailure:
        conn.rollback()
        raise
    except Exception:
        conn.rollback()
        raise
    finally:
        cur.close()


def count_rows(cur, execution_id: str) -> tuple[int, int, int, Optional[str]]:
    cur.execute("SELECT count(*) FROM integration.inbound_event WHERE execution_id=%s", (execution_id,))
    inbox = cur.fetchone()[0]
    cur.execute(
        "SELECT count(*) FROM delivery.task_run_event WHERE run_id=%s AND event_type='sem_infrastructure_observed'",
        (execution_id,),
    )
    obs = cur.fetchone()[0]
    cur.execute("SELECT execution_event_sequence FROM delivery.task_run WHERE id=%s", (execution_id,))
    cursor = cur.fetchone()[0]
    proj = fetch_projection(cur, execution_id)
    return inbox, obs, cursor, (proj or {}).get("dispatch_state")


class Harness:
    def __init__(self, admin_dsn: str):
        self.admin_dsn = admin_dsn
        self.dbname = f"sem_inbox_acceptance_{int(time.time())}"
        self.dsn = None
        self.passed: list[str] = []
        self.failed: list[tuple[str, str]] = []

    def setup(self):
        admin = psycopg2.connect(self.admin_dsn)
        admin.autocommit = True
        cur = admin.cursor()
        cur.execute(f'DROP DATABASE IF EXISTS "{self.dbname}"')
        cur.execute(f'CREATE DATABASE "{self.dbname}"')
        cur.close()
        admin.close()
        parts = self.admin_dsn.rsplit("/", 1)
        self.dsn = parts[0] + "/" + self.dbname
        conn = psycopg2.connect(self.dsn)
        conn.autocommit = True
        cur = conn.cursor()
        schema_sql = (
            __import__("pathlib").Path(__file__).parent / "fixture_schema.sql"
        ).read_text(encoding="utf-8")
        cur.execute(schema_sql)
        cur.execute("INSERT INTO core.principal (id, kind) VALUES (%s, 'service')", (SEM_PRINCIPAL,))
        cur.close()
        conn.close()

    def teardown(self):
        admin = psycopg2.connect(self.admin_dsn)
        admin.autocommit = True
        cur = admin.cursor()
        cur.execute(f'DROP DATABASE IF EXISTS "{self.dbname}" WITH (FORCE)')
        cur.close()
        admin.close()

    def check(self, name: str, fn: Callable[[], None]):
        try:
            fn()
            self.passed.append(name)
            print(f"  PASS {name}")
        except Exception as exc:  # noqa: BLE001 - harness records everything
            self.failed.append((name, f"{type(exc).__name__}: {exc}"))
            print(f"  FAIL {name}: {type(exc).__name__}: {exc}")

    def new_run(self, conn, run_id: str, *, kind="delivery", cursor=0):
        """Create/overwrite the attempt row in its own committed transaction so
        the harness never leaks locks into the scenario transactions."""
        with conn.cursor() as cur:
            cur.execute(
                "INSERT INTO delivery.task_run (id, project_id, tenant_id, task_id, attempt_no, run_kind, execution_event_sequence)"
                " VALUES (%s,%s,%s,%s,1,%s,%s) ON CONFLICT (id) DO UPDATE SET execution_event_sequence=%s",
                (run_id, PROJECT, TENANT, TASK, kind, cursor, cursor),
            )
        conn.commit()


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--dsn", default="postgres://aipm:aipm@127.0.0.1:16433/postgres")
    args = parser.parse_args()

    harness = Harness(args.dsn)
    harness.setup()
    print(f"ephemeral database: {harness.dbname}")

    conn1 = psycopg2.connect(harness.dsn, options="-c lock_timeout=15000")
    conn2 = psycopg2.connect(harness.dsn, options="-c lock_timeout=15000")
    audit = psycopg2.connect(harness.dsn)
    audit.autocommit = True
    acur = audit.cursor()

    try:
        run_scenarios(harness, conn1, conn2, acur)
    finally:
        for c in (conn1, conn2, audit):
            c.close()
        summary_pass = len(harness.passed)
        summary_fail = len(harness.failed)
        harness.teardown()
        print(f"\nRESULT: {summary_pass} passed, {summary_fail} failed (total {summary_pass + summary_fail})")
        if harness.failed:
            for name, detail in harness.failed:
                print(f"  FAILED: {name}: {detail}")
    return 1 if harness.failed else 0


def run_scenarios(h: Harness, conn1, conn2, acur) -> None:
    print("\n== Group 1: baseline Inbox transaction (INBOX-01..09) ==")

    def inbox01():
        run_id = str(uuid.uuid4())
        h.new_run(conn1, run_id)
        ev = envelope("execution.binding_established", run_id, 1, binding_payload(1))
        assert receive_sem_event(conn1, ev) == "accepted"
        inbox, obs, cursor, state = count_rows(acur, run_id)
        assert (inbox, obs, cursor) == (1, 1, 1), f"{inbox},{obs},{cursor}"
        assert state == "bound"
    h.check("H-01 INBOX-01 first event commits inbox+observation+cursor atomically", inbox01)

    def inbox02():
        run_id = str(uuid.uuid4())
        h.new_run(conn1, run_id)
        ev = envelope("execution.binding_established", run_id, 1, binding_payload(1))
        assert receive_sem_event(conn1, ev) == "accepted"
        assert receive_sem_event(conn1, ev) == "duplicate"
        inbox, obs, cursor, _ = count_rows(acur, run_id)
        assert (inbox, obs, cursor) == (1, 1, 1)
    h.check("H-02 INBOX-02 exact replay is duplicate without second observation", inbox02)

    def inbox03():
        run_id = str(uuid.uuid4())
        h.new_run(conn1, run_id)
        ev = envelope("execution.binding_established", run_id, 1, binding_payload(1))
        receive_sem_event(conn1, ev)
        changed = json.loads(json.dumps(ev))
        changed["payload"]["established_at"] = "2026-11-28T13:00:00Z"
        try:
            receive_sem_event(conn1, changed)
            raise AssertionError("changed payload must conflict")
        except Rejected as r:
            assert r.code == "IDEMPOTENCY_CONFLICT", r.code
        inbox, obs, cursor, _ = count_rows(acur, run_id)
        assert (inbox, obs, cursor) == (1, 1, 1)
    h.check("H-03 INBOX-03 same event id changed body is IDEMPOTENCY_CONFLICT", inbox03)

    def inbox05():
        run_id = str(uuid.uuid4())
        h.new_run(conn1, run_id)
        e1 = envelope("execution.binding_established", run_id, 1, binding_payload(1))
        e2 = envelope("execution.binding_established", run_id, 1, binding_payload(1))
        assert receive_sem_event(conn1, e1) == "accepted"
        try:
            receive_sem_event(conn2, e2)
            raise AssertionError("same sequence different event id must conflict")
        except Rejected as r:
            assert r.code == "EVENT_SEQUENCE_CONFLICT", r.code
        inbox, obs, cursor, _ = count_rows(acur, run_id)
        assert (inbox, obs, cursor) == (1, 1, 1)
    h.check("H-04 INBOX-05 same sequence different event ids: one commits, loser conflicts", inbox05)

    def inbox05_backstop():
        """Unique-index backstop: two raw concurrent-shaped inserts bypass the
        application checks entirely; the partial unique index must keep
        exactly one `(execution_id, sequence)` owner. The second insert waits
        on the first's commit exactly as it would under two connections."""
        run_id = str(uuid.uuid4())
        h.new_run(conn1, run_id)
        e1 = envelope("execution.binding_established", run_id, 1, binding_payload(1))
        e2 = envelope("execution.binding_established", run_id, 1, binding_payload(1))
        c1, c2 = conn1.cursor(), conn2.cursor()

        def raw_insert(cur, ev):
            cur.execute("BEGIN")
            cur.execute(
                "INSERT INTO integration.inbound_event"
                " (id, tenant_id, project_id, actor_id, source, event_type, idempotency_key,"
                "  payload, payload_hash, execution_id, execution_event_sequence, event_envelope_hash)"
                " VALUES (%s,%s,%s,%s,'sem',%s,%s,%s,%s,%s,%s,%s) ON CONFLICT DO NOTHING RETURNING id",
                (
                    ev["event_id"], TENANT, PROJECT, SEM_PRINCIPAL, ev["event_type"], ev["event_id"],
                    json.dumps(ev["payload"]), sha256_hex(ev["payload"]),
                    run_id, 1, sha256_hex(ev),
                ),
            )
            return cur.fetchone()

        try:
            w1 = raw_insert(c1, e1)
            conn1.commit()
            w2 = raw_insert(c2, e2)  # serialized behind the unique index
            conn2.commit()
            assert w1 is not None and w2 is None, f"index must admit one owner, got {w1}/{w2}"
        finally:
            c1.close()
            c2.close()
            conn1.rollback()
            conn2.rollback()
        cur = conn1.cursor()
        cur.execute("SELECT count(*) FROM integration.inbound_event WHERE execution_id=%s", (run_id,))
        assert cur.fetchone()[0] == 1, "exactly one inbox row must survive"
        cur.close()
    h.check("H-05 INBOX-05 backstop: partial unique index admits exactly one sequence owner", inbox05_backstop)

    def inbox07():
        run_id = str(uuid.uuid4())
        h.new_run(conn1, run_id)
        ev = envelope("execution.binding_established", run_id, 2, binding_payload(1))
        try:
            receive_sem_event(conn1, ev)
            raise AssertionError("gap must be rejected")
        except Rejected as r:
            assert r.code == "EVENT_SEQUENCE_GAP", r.code
        inbox, obs, cursor, _ = count_rows(acur, run_id)
        assert (inbox, obs, cursor) == (0, 0, 0)
    h.check("H-06 INBOX-07 sequence gap rejected without writes", inbox07)

    def inbox08():
        run_id = str(uuid.uuid4())
        h.new_run(conn1, run_id)
        ev = envelope("execution.binding_established", run_id, 1, binding_payload(1))
        receive_sem_event(conn1, ev)  # commit; response lost
        assert receive_sem_event(conn1, ev) == "duplicate"
        inbox, obs, cursor, _ = count_rows(acur, run_id)
        assert (inbox, obs, cursor) == (1, 1, 1)
    h.check("H-07 INBOX-08 commit-before-ACK replay returns duplicate, cursor stable", inbox08)

    def inbox09():
        run_id = str(uuid.uuid4())
        h.new_run(conn1, run_id)
        ev = envelope("execution.binding_established", run_id, 1, binding_payload(1))
        try:
            receive_sem_event(conn1, ev, fail_after="inbox")
            raise AssertionError("injected failure must abort")
        except IntegrityFailure:
            pass
        inbox, obs, cursor, state = count_rows(acur, run_id)
        assert (inbox, obs, cursor, state) == (0, 0, 0, None)
    h.check("H-08 INBOX-09 crash after Inbox insert rolls back everything", inbox09)

    def inbox20_21():
        run_id = str(uuid.uuid4())
        h.new_run(conn1, run_id)
        ev = envelope("execution.binding_established", run_id, 1, binding_payload(1))
        for point in ("observation", "cursor"):
            try:
                receive_sem_event(conn1, json.loads(json.dumps(ev)), fail_after=point)
                raise AssertionError(f"injected failure at {point} must abort")
            except IntegrityFailure:
                pass
        inbox, obs, cursor, state = count_rows(acur, run_id)
        assert (inbox, obs, cursor, state) == (0, 0, 0, None)
    h.check("H-09 INBOX-20/21 failure after observation/cursor rolls back all writes", inbox20_21)

    print("\n== Group 2: ordered concurrency (INBOX-19) ==")

    results: dict[str, str] = {}

    def worker(conn, ev, barrier, *, retries=False):
        barrier.wait()
        key = f"{ev['event_id']}@{id(conn)}"
        for attempt in range(3):
            try:
                results[key] = receive_sem_event(conn, ev)
                return
            except Rejected as r:
                results[key] = r.code
                if retries and r.code == "EVENT_SEQUENCE_GAP" and attempt < 2:
                    time.sleep(0.5)
                    continue
                return
            except Exception as exc:  # record everything, never hang silently
                results[key] = f"{type(exc).__name__}: {exc}"
                return

    def inbox19():
        run_id = str(uuid.uuid4())
        h.new_run(conn1, run_id)
        results.clear()
        ev1 = envelope("execution.binding_established", run_id, 1, binding_payload(1))
        ev2 = envelope("execution.infrastructure_uncertain", run_id, 2, {
            "binding_epoch": 1, "uncertainty_code": "wss_disconnected", "uncertainty_scope": "delivery",
            "runner_id": RUNNER, "runner_key_version": 1, "boot_id": BOOT,
            "supervisor_instance_id": SUPERVISOR, "since": "2026-11-28T12:00:00Z",
            "reconciliation_required": True, "reservation_retained": True,
        })
        barrier = threading.Barrier(2)
        t1 = threading.Thread(target=worker, args=(conn1, ev1, barrier), kwargs={"retries": True})
        t2 = threading.Thread(target=worker, args=(conn2, ev2, barrier), kwargs={"retries": True})
        t1.start(); t2.start(); t1.join(30); t2.join(30)
        assert not t1.is_alive() and not t2.is_alive(), "concurrent workers hung"
        assert results[f"{ev1['event_id']}@{id(conn1)}"] == "accepted", results
        assert results[f"{ev2['event_id']}@{id(conn2)}"] == "accepted", results
        inbox, obs, cursor, state = count_rows(acur, run_id)
        assert (inbox, obs, cursor) == (2, 2, 2), f"{inbox},{obs},{cursor}"
        assert state == "uncertain"
        acur.execute(
            "SELECT dedupe_tag FROM delivery.task_run_event WHERE run_id=%s"
            " AND event_type='sem_infrastructure_observed' ORDER BY occurred_at, dedupe_tag",
            (run_id,),
        )
        assert [r[0] for r in acur.fetchall()] == ["1", "2"]
    h.check("H-10 INBOX-19 concurrent N and N+1 serialize to ordered cursor N+1", inbox19)

    print("\n== Group 3: binding projection rules (BIND-*) ==")

    def bind03():
        run_id = str(uuid.uuid4())
        h.new_run(conn1, run_id)
        receive_sem_event(conn1, envelope("execution.binding_established", run_id, 1, binding_payload(1)))
        same_epoch_other_tuple = envelope(
            "execution.infrastructure_uncertain", run_id, 2,
            {
                "binding_epoch": 1, "uncertainty_code": "heartbeat_stale", "uncertainty_scope": "delivery",
                "runner_id": "66666666-6666-4666-8666-666666666666", "runner_key_version": 1,
                "boot_id": BOOT, "supervisor_instance_id": SUPERVISOR,
                "since": "2026-11-28T12:00:00Z", "reconciliation_required": True,
                "reservation_retained": True,
            },
        )
        try:
            receive_sem_event(conn1, same_epoch_other_tuple)
            raise AssertionError("same epoch different tuple must reject")
        except Rejected as r:
            assert r.code == "BINDING_IDENTITY_MISMATCH", r.code
        _, obs, cursor, state = count_rows(acur, run_id)
        assert (obs, cursor, state) == (1, 1, "bound")
    h.check("H-11 BIND-03 same epoch changed runner tuple rejects (identity mismatch)", bind03)

    def bind04():
        run_id = str(uuid.uuid4())
        h.new_run(conn1, run_id)
        receive_sem_event(conn1, envelope("execution.binding_established", run_id, 1, binding_payload(1)))
        # release with exit evidence -> released
        receive_sem_event(conn1, envelope("execution.release_status", run_id, 2, {
            "release_id": str(uuid.uuid4()), "binding_epoch": 1, "runner_id": RUNNER,
            "runner_key_version": 1, "boot_id": BOOT, "supervisor_instance_id": SUPERVISOR,
            "release_state": "requested", "observed_at": "2026-11-28T12:00:01Z",
        }))
        receive_sem_event(conn1, envelope("execution.release_status", run_id, 3, {
            "release_id": str(uuid.uuid4()), "binding_epoch": 1, "runner_id": RUNNER,
            "runner_key_version": 1, "boot_id": BOOT, "supervisor_instance_id": SUPERVISOR,
            "release_state": "released", "process_exit_evidence_id": str(uuid.uuid4()),
            "observed_at": "2026-11-28T12:00:02Z",
        }))
        # stale epoch-1 binding replay under a new event id
        late = envelope("execution.binding_established", run_id, 4, binding_payload(1))
        try:
            receive_sem_event(conn1, late)
            raise AssertionError("late epoch-1 binding must reject")
        except Rejected as r:
            assert r.code == "DUPLICATE_SEQUENCE_OWNED", r.code
        _, obs, cursor, state = count_rows(acur, run_id)
        assert state == "released"
        assert cursor == 3
    h.check("H-12 BIND-04/BIND-11 lower/stale epoch event after release rejects without regression", bind04)

    def bind05():
        run_id = str(uuid.uuid4())
        h.new_run(conn1, run_id)
        receive_sem_event(conn1, envelope("execution.binding_established", run_id, 1, binding_payload(1)))
        receive_sem_event(conn1, envelope("execution.release_status", run_id, 2, {
            "release_id": str(uuid.uuid4()), "binding_epoch": 1, "runner_id": RUNNER,
            "runner_key_version": 1, "boot_id": BOOT, "supervisor_instance_id": SUPERVISOR,
            "release_state": "released", "process_exit_evidence_id": str(uuid.uuid4()),
            "observed_at": "2026-11-28T12:00:02Z",
        }))
        receive_sem_event(conn1, envelope("execution.binding_established", run_id, 3, binding_payload(2)))
        inbox, obs, cursor, state = count_rows(acur, run_id)
        proj = fetch_projection(acur, run_id)
        assert (inbox, obs, cursor) == (3, 3, 3)
        assert state == "bound" and proj["binding_epoch"] == 2
        assert proj["process_exit_evidence_id"] is None  # rebind clears old evidence
    h.check("H-13 BIND-05 higher epoch after positive release proof atomically replaces tuple", bind05)

    def bind07():
        run_id = str(uuid.uuid4())
        h.new_run(conn1, run_id)
        receive_sem_event(conn1, envelope("execution.binding_established", run_id, 1, binding_payload(1)))
        receive_sem_event(conn1, envelope("execution.infrastructure_uncertain", run_id, 2, {
            "binding_epoch": 1, "uncertainty_code": "host_unreachable", "uncertainty_scope": "runner_host",
            "runner_id": RUNNER, "runner_key_version": 1, "boot_id": BOOT,
            "supervisor_instance_id": SUPERVISOR, "since": "2026-11-28T12:00:00Z",
            "reconciliation_required": True, "reservation_retained": True,
        }))
        rebind = envelope("execution.binding_established", run_id, 3, binding_payload(2))
        try:
            receive_sem_event(conn1, rebind)
            raise AssertionError("rebind while uncertain must reject")
        except Rejected as r:
            assert r.code == "PRIOR_BINDING_UNCERTAIN", r.code
        _, obs, cursor, state = count_rows(acur, run_id)
        assert (obs, cursor, state) == (2, 2, "uncertain")
    h.check("H-14 BIND-07 higher epoch while prior binding uncertain rejects and retains quarantine", bind07)

    def bind08():
        run_id = str(uuid.uuid4())
        h.new_run(conn1, run_id)
        results.clear()
        e1 = envelope("execution.binding_established", run_id, 1, binding_payload(1))
        e2 = envelope("execution.binding_established", run_id, 1, binding_payload(1))
        barrier = threading.Barrier(2)
        t1 = threading.Thread(target=worker, args=(conn1, e1, barrier))
        t2 = threading.Thread(target=worker, args=(conn2, e2, barrier))
        t1.start(); t2.start(); t1.join(30); t2.join(30)
        assert not t1.is_alive() and not t2.is_alive(), "concurrent workers hung"
        inbox, obs, cursor, state = count_rows(acur, run_id)
        assert (inbox, obs, cursor) == (1, 1, 1), f"{inbox},{obs},{cursor}"
        assert state == "bound"
        assert sorted(results.values()) == ["EVENT_SEQUENCE_CONFLICT", "accepted"], results
    h.check("H-15 BIND-08 concurrent first-binding serializes; exactly one wins", bind08)

    def bind13():
        run_id = str(uuid.uuid4())
        h.new_run(conn1, run_id)
        results.clear()
        e1 = envelope("execution.binding_established", run_id, 1, binding_payload(1))
        e2 = envelope("execution.binding_established", run_id, 2, binding_payload(2))
        barrier = threading.Barrier(2)
        t1 = threading.Thread(target=worker, args=(conn1, e1, barrier))
        # epoch2 carries sequence 2: a GAP against an uncommitted epoch1 is the
        # correct first outcome; the at-least-once retry then surfaces the
        # semantic rejection (no positive release/isolation proof for epoch 2).
        t2 = threading.Thread(target=worker, args=(conn2, e2, barrier), kwargs={"retries": True})
        t1.start(); t2.start(); t1.join(30); t2.join(30)
        assert not t1.is_alive() and not t2.is_alive(), "concurrent workers hung"
        inbox, obs, cursor, state = count_rows(acur, run_id)
        assert (inbox, obs, cursor) == (1, 1, 1), f"{inbox},{obs},{cursor}"
        assert state == "bound" and fetch_projection(acur, run_id)["binding_epoch"] == 1
        assert results[f"{e1['event_id']}@{id(conn1)}"] == "accepted", results
        assert results[f"{e2['event_id']}@{id(conn2)}"] == "REBIND_NOT_AUTHORIZED", results
    h.check("H-16 BIND-13 two epochs in flight: epoch1 wins, epoch2 has no release proof", bind13)

    def bind09():
        run_id = str(uuid.uuid4())
        h.new_run(conn1, run_id)
        ev = envelope("execution.binding_established", run_id, 1, binding_payload(1))
        try:
            receive_sem_event(conn1, ev, fail_after="cursor")
            raise AssertionError("pre-commit failure must abort")
        except IntegrityFailure:
            pass
        inbox, obs, cursor, state = count_rows(acur, run_id)
        assert (inbox, obs, cursor, state) == (0, 0, 0, None)
        assert receive_sem_event(conn1, ev) == "accepted"  # exact replay succeeds
    h.check("H-17 BIND-09 mid-transaction failure rolls back all four writes; replay succeeds", bind09)

    def bind06():
        run_id = str(uuid.uuid4())
        h.new_run(conn1, run_id)
        receive_sem_event(conn1, envelope("execution.binding_established", run_id, 1, binding_payload(1)))
        disposition = str(uuid.uuid4())
        with conn1.cursor() as cur:
            cur.execute("BEGIN")
            cur.execute("SELECT task_run_id FROM delivery.task_run_sem_execution WHERE task_run_id=%s FOR UPDATE", (run_id,))
            cur.execute(
                "UPDATE delivery.task_run_sem_execution SET dispatch_state='host_isolated',"
                " host_isolation_disposition_id=%s, last_event_sequence=last_event_sequence,"
                " updated_at=now() WHERE task_run_id=%s",
                (disposition, run_id),
            )
            conn1.commit()
        receive_sem_event(conn1, envelope("execution.binding_established", run_id, 2, binding_payload(2)))
        proj = fetch_projection(acur, run_id)
        assert proj["dispatch_state"] == "bound" and proj["binding_epoch"] == 2
        assert proj["host_isolation_disposition_id"] is None  # cleared by rebind
    h.check("H-18 BIND-06 rebind after explicit host-isolation disposition reference", bind06)

    def bind12():
        run_id = str(uuid.uuid4())
        h.new_run(conn1, run_id)
        receive_sem_event(conn1, envelope("execution.binding_established", run_id, 1, binding_payload(1)))
        stale_key = envelope(
            "execution.infrastructure_uncertain", run_id, 2,
            {
                "binding_epoch": 1, "uncertainty_code": "delivery_ack_unknown", "uncertainty_scope": "delivery",
                "runner_id": RUNNER, "runner_key_version": 99, "boot_id": BOOT,
                "supervisor_instance_id": SUPERVISOR, "since": "2026-11-28T12:00:00Z",
                "reconciliation_required": True, "reservation_retained": True,
            },
        )
        try:
            receive_sem_event(conn1, stale_key)
            raise AssertionError("stale runner key version must reject")
        except Rejected as r:
            assert r.code == "BINDING_IDENTITY_MISMATCH", r.code
        _, obs, cursor, _ = count_rows(acur, run_id)
        assert (obs, cursor) == (1, 1)
    h.check("H-19 BIND-12 stale runner_key_version observation rejects, cursor unchanged", bind12)

    print("\n== Group 4: unbound release / sixth event (INBOX-50..54, UNBOUND-*) ==")

    def unbound01():
        run_id = str(uuid.uuid4())
        h.new_run(conn1, run_id)
        ev = envelope("execution.unbound_release_applied", run_id, 1, unbound_payload(str(uuid.uuid4()), str(uuid.uuid4())))
        assert receive_sem_event(conn1, ev) == "accepted"
        inbox, obs, cursor, state = count_rows(acur, run_id)
        assert (inbox, obs, cursor) == (1, 1, 1)
        assert state == "released_unbound"
        proj = fetch_projection(acur, run_id)
        assert proj["dispatch_fence_id"] is not None and proj["binding_epoch"] is None and proj["runner_id"] is None
    h.check("H-20 INBOX-50 first sixth event creates released_unbound tombstone", unbound01)

    def unbound02():
        run_id = str(uuid.uuid4())
        h.new_run(conn1, run_id)
        ev = envelope("execution.unbound_release_applied", run_id, 1, unbound_payload(str(uuid.uuid4()), str(uuid.uuid4())))
        receive_sem_event(conn1, ev)
        before = fetch_projection(acur, run_id)
        assert receive_sem_event(conn1, ev) == "duplicate"
        after = fetch_projection(acur, run_id)
        assert before["updated_at"] == after["updated_at"] and before["last_event_id"] == after["last_event_id"]
        inbox, obs, cursor, _ = count_rows(acur, run_id)
        assert (inbox, obs, cursor) == (1, 1, 1)
    h.check("H-21 INBOX-51 duplicate sixth event ACKs without rewriting projection", unbound02)

    def unbound03():
        run_id = str(uuid.uuid4())
        h.new_run(conn1, run_id)
        receive_sem_event(conn1, envelope("execution.binding_established", run_id, 1, binding_payload(1)))
        ev = envelope("execution.unbound_release_applied", run_id, 2, unbound_payload(str(uuid.uuid4()), str(uuid.uuid4())))
        try:
            receive_sem_event(conn1, ev)
            raise AssertionError("sixth event after binding must reject")
        except Rejected as r:
            assert r.code == "BINDING_ALREADY_EXISTS", r.code
        _, obs, cursor, state = count_rows(acur, run_id)
        assert (obs, cursor, state) == (1, 1, "bound")
    h.check("H-22 INBOX-52/UNBOUND-03 sixth event after binding rejects", unbound03)

    def unbound04():
        run_id = str(uuid.uuid4())
        h.new_run(conn1, run_id)
        receive_sem_event(conn1, envelope("execution.unbound_release_applied", run_id, 1, unbound_payload(str(uuid.uuid4()), str(uuid.uuid4()))))
        late_binding = envelope("execution.binding_established", run_id, 2, binding_payload(7))
        try:
            receive_sem_event(conn1, late_binding)
            raise AssertionError("binding after tombstone must reject")
        except Rejected as r:
            assert r.code == "EXECUTION_RELEASED_UNBOUND", r.code
        _, obs, cursor, state = count_rows(acur, run_id)
        assert (obs, cursor, state) == (1, 1, "released_unbound")
    h.check("H-23 INBOX-53/UNBOUND-04 binding after released_unbound tombstone rejects regardless of epoch", unbound04)

    def unbound05():
        run_id = str(uuid.uuid4())
        h.new_run(conn1, run_id)
        ev = envelope("execution.unbound_release_applied", run_id, 1, unbound_payload(str(uuid.uuid4()), str(uuid.uuid4())))
        try:
            receive_sem_event(conn1, ev, fail_after="observation")
            raise AssertionError("mid-transaction failure must abort")
        except IntegrityFailure:
            pass
        inbox, obs, cursor, state = count_rows(acur, run_id)
        assert (inbox, obs, cursor, state) == (0, 0, 0, None)
        assert receive_sem_event(conn1, ev) == "accepted"
    h.check("H-24 UNBOUND-10 sixth-event mid-transaction failure rolls back all four writes; replay idempotent", unbound05)

    def inbox54():
        run_id = str(uuid.uuid4())
        h.new_run(conn1, run_id)
        results.clear()
        binding = envelope("execution.binding_established", run_id, 1, binding_payload(1))
        tombstone = envelope("execution.unbound_release_applied", run_id, 1, unbound_payload(str(uuid.uuid4()), str(uuid.uuid4())))
        barrier = threading.Barrier(2)

        def tagged_worker(conn, ev, tag):
            barrier.wait()
            try:
                results[tag] = receive_sem_event(conn, ev)
            except Rejected as r:
                results[tag] = r.code
            except Exception as exc:
                results[tag] = f"{type(exc).__name__}: {exc}"

        t1 = threading.Thread(target=tagged_worker, args=(conn1, binding, "binding"))
        t2 = threading.Thread(target=tagged_worker, args=(conn2, tombstone, "tombstone"))
        t1.start(); t2.start(); t1.join(30); t2.join(30)
        assert not t1.is_alive() and not t2.is_alive(), "concurrent workers hung"
        inbox, obs, cursor, state = count_rows(acur, run_id)
        assert (inbox, obs, cursor) == (1, 1, 1), f"{inbox},{obs},{cursor}"
        dispositions = sorted(results.values())
        assert dispositions in (["BINDING_ALREADY_EXISTS", "accepted"], ["EVENT_SEQUENCE_CONFLICT", "accepted"]), results
        assert state in ("bound", "released_unbound")
    h.check("H-25 INBOX-54/UNBOUND-09 release-vs-binding race yields exactly one terminal state", inbox54)

    def unbound08():
        run_id = str(uuid.uuid4())
        h.new_run(conn1, run_id)
        leaked = envelope("execution.unbound_release_applied", run_id, 1, unbound_payload(str(uuid.uuid4()), str(uuid.uuid4())))
        leaked["payload"]["binding_epoch"] = 3  # D04-F05: tombstone must not carry identity
        try:
            receive_sem_event(conn1, leaked)
            raise AssertionError("tombstone carrying binding_epoch must reject")
        except Rejected as r:
            assert r.code == "TOMBSTONE_CARRIES_IDENTITY", r.code
        # DDL backstop: direct released_unbound insert without fence violates tuple CHECK
        cur = conn1.cursor()
        try:
            cur.execute("BEGIN")
            cur.execute(
                "INSERT INTO delivery.task_run_sem_execution"
                " (task_run_id, tenant_id, project_id, dispatch_state, last_event_id, last_event_sequence, released_at)"
                " VALUES (%s,%s,%s,'released_unbound',%s,1,now())",
                (run_id, TENANT, PROJECT, str(uuid.uuid4())),
            )
            raise AssertionError("tuple CHECK must reject fenceless released_unbound")
        except pg_errors.CheckViolation:
            conn1.rollback()
        finally:
            cur.close()
    h.check("H-26 INBOX-56/UNBOUND-08 tombstone shape enforced by app check + DDL tuple CHECK", unbound08)

    def inbox57():
        run_id = str(uuid.uuid4())
        h.new_run(conn1, run_id)
        bad = envelope("execution.unbound_release_applied", run_id, 1, unbound_payload(str(uuid.uuid4()), str(uuid.uuid4())))
        bad["payload"]["disposition"] = "released"
        try:
            receive_sem_event(conn1, bad)
            raise AssertionError("wrong disposition must reject")
        except Rejected as r:
            assert r.code == "BAD_TOMBSTONE_DISPOSITION", r.code
        inbox, obs, cursor, state = count_rows(acur, run_id)
        assert (inbox, obs, cursor, state) == (0, 0, 0, None)
    h.check("H-27 INBOX-57 sixth event with non-tombstone disposition rejects before transaction writes", inbox57)

    print("\n== Group 5: cross-run/global identity (INBOX-10/25/26) + parse strictness ==")

    def inbox25():
        run_a, run_b = str(uuid.uuid4()), str(uuid.uuid4())
        h.new_run(conn1, run_a)
        h.new_run(conn1, run_b)
        shared_id = str(uuid.uuid4())
        ev_a = envelope("execution.binding_established", run_a, 1, binding_payload(1), event_id=shared_id)
        ev_b = envelope("execution.binding_established", run_b, 1, binding_payload(1), event_id=shared_id)
        assert receive_sem_event(conn1, ev_a) == "accepted"
        try:
            receive_sem_event(conn1, ev_b)
            raise AssertionError("cross-run event id reuse must conflict")
        except Rejected as r:
            assert r.code == "IDEMPOTENCY_CONFLICT", r.code
        inbox_a, _, cursor_a, _ = count_rows(acur, run_a)
        inbox_b, _, cursor_b, _ = count_rows(acur, run_b)
        assert (inbox_a, cursor_a) == (1, 1) and (inbox_b, cursor_b) == (0, 0)
    h.check("H-28 INBOX-25/26 same global event id from another run conflicts without cross-run writes", inbox25)

    def dup_members():
        bad_body = '{"event_id": "%s", "event_id": "%s"}' % (str(uuid.uuid4()), str(uuid.uuid4()))
        try:
            parse_strict(bad_body)
            raise AssertionError("duplicate members must be rejected")
        except ValueError:
            pass
    h.check("H-29 INBOX-24/34 duplicate JSON members rejected before persistence", dup_members)

    def nonsem_check():
        cur = conn1.cursor()
        try:
            cur.execute("BEGIN")
            cur.execute(
                "INSERT INTO integration.inbound_event"
                " (id, tenant_id, project_id, actor_id, source, event_type, idempotency_key,"
                "  payload, payload_hash, execution_id, execution_event_sequence, event_envelope_hash)"
                " VALUES (%s, %s, %s, %s, %s, %s, %s, %s, %s, %s, %s, %s)",
                (
                    str(uuid.uuid4()), TENANT, PROJECT, SEM_PRINCIPAL,
                    "generic", "generic.event", "generic-key-1",
                    "{}", sha256_hex({}),  # SEM-only columns must stay NULL for non-SEM
                    str(uuid.uuid4()), 1, sha256_hex({}),
                ),
            )
            raise AssertionError("non-SEM row with SEM columns must violate the source CHECK")
        except pg_errors.CheckViolation:
            conn1.rollback()
        finally:
            cur.close()
    h.check("H-30 INBOX-36..38 source CHECK truth table: non-SEM row with SEM fields rejects", nonsem_check)

    print("\n== Group 6: R2-04 lock-order concurrency (INBOX-58/59) ==")

    def inbox58():
        run_id = str(uuid.uuid4())
        h.new_run(conn1, run_id)
        results.clear()
        ev = envelope("execution.binding_established", run_id, 1, binding_payload(1))
        barrier = threading.Barrier(2)
        t1 = threading.Thread(target=worker, args=(conn1, ev, barrier))
        t2 = threading.Thread(target=worker, args=(conn2, json.loads(json.dumps(ev)), barrier))
        t1.start(); t2.start(); t1.join(30); t2.join(30)
        assert not t1.is_alive() and not t2.is_alive(), "concurrent workers hung"
        inbox, obs, cursor, state = count_rows(acur, run_id)
        assert (inbox, obs, cursor) == (1, 1, 1), f"{inbox},{obs},{cursor}"
        assert state == "bound"
        assert sorted(results.values()) == ["accepted", "duplicate"], results
    h.check("H-31 INBOX-58 two connections, identical event_id: exactly one applies, other duplicates", inbox58)

    def inbox59():
        run_id = str(uuid.uuid4())
        h.new_run(conn1, run_id)
        results.clear()
        ev = envelope("execution.binding_established", run_id, 1, binding_payload(1))
        barrier = threading.Barrier(2)
        t1 = threading.Thread(target=worker, args=(conn1, ev, barrier))
        t2 = threading.Thread(target=worker, args=(conn2, json.loads(json.dumps(ev)), barrier))
        t1.start(); t2.start(); t1.join(30); t2.join(30)
        assert not t1.is_alive() and not t2.is_alive(), "concurrent workers hung"
        inbox, obs, cursor, state = count_rows(acur, run_id)
        assert (inbox, obs, cursor, state) == (1, 1, 1, "bound")
        proj = fetch_projection(acur, run_id)
        assert proj["binding_event_id"] == ev["event_id"] and proj["binding_event_sequence"] == 1
        assert sorted(results.values()) == ["accepted", "duplicate"], results
    h.check("H-32 INBOX-59 first binding vs its exact duplicate concurrently: bound exactly once, same lock order", inbox59)

    print("\n== Group 7: R2-03 eligible/last_event semantics (INBOX-60..66) ==")

    def make_eligible(run_id: str) -> None:
        """Simulates the AI-PM dispatch-path writer: creates the eventless
        projection row under the Run lock. last_event_id stays NULL — no SEM
        event exists yet and request_id/release_id/task_run_id may never stand
        in for one."""
        cur = conn1.cursor()
        try:
            cur.execute("BEGIN")
            cur.execute("SELECT id FROM delivery.task_run WHERE id=%s FOR UPDATE", (run_id,))
            cur.execute(
                "INSERT INTO delivery.task_run_sem_execution"
                " (task_run_id, tenant_id, project_id, dispatch_state, last_event_sequence)"
                " VALUES (%s,%s,%s,'eligible',0)",
                (run_id, TENANT, PROJECT),
            )
            conn1.commit()
        finally:
            cur.close()

    def inbox60():
        run_id = str(uuid.uuid4())
        h.new_run(conn1, run_id)
        make_eligible(run_id)
        proj = fetch_projection(acur, run_id)
        assert proj["dispatch_state"] == "eligible"
        assert proj["last_event_id"] is None and proj["last_event_sequence"] == 0
    h.check("H-33 INBOX-60 eligible row exists legally without any SEM event_id", inbox60)

    def inbox61():
        run_id = str(uuid.uuid4())
        h.new_run(conn1, run_id)
        make_eligible(run_id)
        ev = envelope("execution.binding_established", run_id, 1, binding_payload(1))
        assert receive_sem_event(conn1, ev) == "accepted"
        proj = fetch_projection(acur, run_id)
        assert proj["dispatch_state"] == "bound" and proj["binding_epoch"] == 1
        assert str(proj["last_event_id"]) == ev["event_id"] and proj["last_event_sequence"] == 1
        assert str(proj["binding_event_id"]) == ev["event_id"]
    h.check("H-34 INBOX-61 eligible + first epoch=1 binding event transitions to bound with real last_event", inbox61)

    def inbox62():
        run_id = str(uuid.uuid4())
        h.new_run(conn1, run_id)
        make_eligible(run_id)
        ev = envelope("execution.binding_established", run_id, 1, binding_payload(1))
        try:
            receive_sem_event(conn1, ev, fail_after="observation")
            raise AssertionError("mid-transaction failure must abort")
        except IntegrityFailure:
            pass
        proj = fetch_projection(acur, run_id)
        assert proj["dispatch_state"] == "eligible"
        assert proj["last_event_id"] is None and proj["last_event_sequence"] == 0
        assert receive_sem_event(conn1, ev) == "accepted"
    h.check("H-35 INBOX-62 first-bind transaction failure keeps eligible with last_event_id NULL; replay succeeds", inbox62)

    def inbox63():
        run_id = str(uuid.uuid4())
        h.new_run(conn1, run_id)
        make_eligible(run_id)
        ev = envelope("execution.binding_established", run_id, 1, binding_payload(2))
        try:
            receive_sem_event(conn1, ev)
            raise AssertionError("eligible must reject epoch=2 as its first binding")
        except Rejected as r:
            assert r.code == "FIRST_BIND_EPOCH_MUST_BE_1", r.code
        proj = fetch_projection(acur, run_id)
        assert proj["dispatch_state"] == "eligible" and proj["last_event_id"] is None
    h.check("H-36 INBOX-63 eligible rejects epoch=2 first binding", inbox63)

    def inbox64():
        run_id = str(uuid.uuid4())
        h.new_run(conn1, run_id)
        cur = conn1.cursor()
        try:
            cur.execute("BEGIN")
            cur.execute(
                "INSERT INTO delivery.task_run_sem_execution"
                " (task_run_id, tenant_id, project_id, dispatch_state, last_event_id, last_event_sequence)"
                " VALUES (%s,%s,%s,'eligible',%s,0)",
                (run_id, TENANT, PROJECT, str(uuid.uuid4())),
            )
            raise AssertionError("(seq=0, id non-null) must violate the pair CHECK")
        except pg_errors.CheckViolation:
            conn1.rollback()
        try:
            cur.execute("BEGIN")
            cur.execute(
                "INSERT INTO delivery.task_run_sem_execution"
                " (task_run_id, tenant_id, project_id, dispatch_state, binding_epoch, runner_id,"
                "  runner_key_version, boot_id, supervisor_instance_id, delivery_id,"
                "  binding_event_id, binding_event_sequence, last_event_sequence, last_event_id, first_bound_at)"
                " VALUES (%s,%s,%s,'bound',1,%s,1,'boot-x',%s,%s,%s,1,1,NULL,now())",
                (run_id, TENANT, PROJECT, RUNNER, SUPERVISOR, DELIVERY, str(uuid.uuid4())),
            )
            raise AssertionError("(seq>=1, id NULL) must violate the pair CHECK")
        except pg_errors.CheckViolation:
            conn1.rollback()
        finally:
            cur.close()
    h.check("H-37 INBOX-64 last_event pair CHECK truth table rejects both unpaired shapes", inbox64)

    def inbox65():
        run_id = str(uuid.uuid4())
        h.new_run(conn1, run_id)
        cur = conn1.cursor()
        try:
            cur.execute("BEGIN")
            cur.execute(
                "INSERT INTO delivery.task_run_sem_execution"
                " (task_run_id, tenant_id, project_id, dispatch_state, dispatch_fence_id,"
                "  last_event_sequence, released_at)"
                " VALUES (%s,%s,%s,'released_unbound',%s,0,now())",
                (run_id, TENANT, PROJECT, str(uuid.uuid4())),
            )
            raise AssertionError("released_unbound without a real SEM event identity must violate the tuple CHECK")
        except pg_errors.CheckViolation:
            conn1.rollback()
        finally:
            cur.close()
    h.check("H-38 INBOX-65 released_unbound requires a real unbound-release event identity", inbox65)

    def inbox66():
        run_id = str(uuid.uuid4())
        h.new_run(conn1, run_id)
        ev = envelope("execution.binding_established", run_id, 1, binding_payload(1))
        receive_sem_event(conn1, ev)
        before = fetch_projection(acur, run_id)
        assert receive_sem_event(conn1, ev) == "duplicate"
        after = fetch_projection(acur, run_id)
        assert before["binding_event_id"] == after["binding_event_id"]
        assert before["updated_at"] == after["updated_at"]
    h.check("H-39 INBOX-66 duplicate first binding event ACKs without rewriting the projection", inbox66)

    print("\n== Group 8: R2-05 host-isolation resolution event (INBOX-67..71) ==")

    def resolution_payload(run_id: str, epoch: int, *, disposition="host_physically_isolated", runner=RUNNER, key_version=1, boot=BOOT, supervisor=SUPERVISOR, launch=None, containment=None):
        # R2-P1: launch_id/containment_id/reason are mandatory copies of the
        # D-03 record for every disposition (sem schema requires them).
        return {
            "resolution_id": str(uuid.uuid4()),
            "disposition": disposition,
            "runner_id": runner,
            "runner_key_version": key_version,
            "boot_id": boot,
            "supervisor_instance_id": supervisor,
            "binding_epoch": epoch,
            "launch_id": launch or str(uuid.uuid4()),
            "containment_id": containment or f"sem-exec-{run_id[:8]}",
            "resolved_at": "2026-11-29T12:00:00Z",
            "reason": "on-site inspection: host powered off and storage removed from service",
        }

    def process_started_payload(epoch: int, *, launch: str, containment: str) -> dict:
        # Protocol-conformant ProcessObservedPayload (observation=started):
        # launch_id/containment_id at payload top level, process_identity nested.
        return {
            "binding_epoch": epoch,
            "runner_id": RUNNER,
            "runner_key_version": 1,
            "boot_id": BOOT,
            "supervisor_instance_id": SUPERVISOR,
            "launch_id": launch,
            "containment_id": containment,
            "observation": "started",
            "observed_at": "2026-11-29T12:00:00Z",
            "process_identity": {
                "pid": 4312,
                "process_start_identity": "proc-start-76",
                "cgroup_path": f"/system.slice/{containment}.scope",
                "systemd_invocation_id": str(uuid.uuid4()),
            },
        }

    def inbox67():
        run_id = str(uuid.uuid4())
        h.new_run(conn1, run_id)
        launch, containment = str(uuid.uuid4()), f"sem-exec-{run_id[:8]}"
        receive_sem_event(conn1, envelope("execution.binding_established", run_id, 1, binding_payload(1)))
        # R2-P1-FIX2: physical isolation applies only after the process identity
        # is durably recorded on the projection (fail-closed).
        receive_sem_event(conn1, envelope("harness.process_observed", run_id, 2,
                                          process_started_payload(1, launch=launch, containment=containment)))
        ev = envelope("execution.host_isolation_resolution_applied", run_id, 3,
                      resolution_payload(run_id, 1, launch=launch, containment=containment))
        assert receive_sem_event(conn1, ev) == "accepted"
        proj = fetch_projection(acur, run_id)
        assert proj["dispatch_state"] == "host_isolated"
        assert str(proj["host_isolation_disposition_id"]) == ev["payload"]["resolution_id"]
        assert str(proj["last_event_id"]) == ev["event_id"] and proj["last_event_sequence"] == 3
    h.check("H-40 INBOX-67 host_physically_isolated resolution applies on exact tuple+epoch+identity match", inbox67)

    def inbox68():
        run_id = str(uuid.uuid4())
        h.new_run(conn1, run_id)
        receive_sem_event(conn1, envelope("execution.binding_established", run_id, 1, binding_payload(1)))
        stale_boot = envelope("execution.host_isolation_resolution_applied", run_id, 2,
                              resolution_payload(run_id, 1, boot="boot-OLD"))
        try:
            receive_sem_event(conn1, stale_boot)
            raise AssertionError("old-boot resolution must not match the current binding")
        except Rejected as r:
            assert r.code == "RESOLUTION_IDENTITY_MISMATCH", r.code
        stale_epoch = envelope("execution.host_isolation_resolution_applied", run_id, 2, resolution_payload(run_id, 9))
        try:
            receive_sem_event(conn1, stale_epoch)
            raise AssertionError("older-epoch resolution must not match the current binding")
        except Rejected as r:
            assert r.code == "RESOLUTION_IDENTITY_MISMATCH", r.code
        proj = fetch_projection(acur, run_id)
        assert proj["dispatch_state"] == "bound" and proj["host_isolation_disposition_id"] is None
    h.check("H-41 INBOX-68 resolution for another boot/epoch never touches the current binding", inbox68)

    def inbox69():
        run_id = str(uuid.uuid4())
        h.new_run(conn1, run_id)
        launch, containment = str(uuid.uuid4()), f"sem-exec-{run_id[:8]}"
        receive_sem_event(conn1, envelope("execution.binding_established", run_id, 1, binding_payload(1)))
        receive_sem_event(conn1, envelope("harness.process_observed", run_id, 2,
                                          process_started_payload(1, launch=launch, containment=containment)))
        ev = envelope("execution.host_isolation_resolution_applied", run_id, 3,
                      resolution_payload(run_id, 1, launch=launch, containment=containment))
        receive_sem_event(conn1, ev)
        before = fetch_projection(acur, run_id)
        assert receive_sem_event(conn1, ev) == "duplicate"
        after = fetch_projection(acur, run_id)
        assert before["host_isolation_disposition_id"] == after["host_isolation_disposition_id"]
        assert before["updated_at"] == after["updated_at"]
    h.check("H-42 INBOX-69 duplicate resolution event ACKs without rewriting the projection", inbox69)

    def inbox70():
        run_id = str(uuid.uuid4())
        h.new_run(conn1, run_id)
        receive_sem_event(conn1, envelope("execution.binding_established", run_id, 1, binding_payload(1)))
        ev = envelope("execution.host_isolation_resolution_applied", run_id, 2,
                      resolution_payload(run_id, 1, disposition="inspection_inconclusive"))
        assert receive_sem_event(conn1, ev) == "accepted"
        proj = fetch_projection(acur, run_id)
        assert proj["dispatch_state"] == "bound"
        assert proj["host_isolation_disposition_id"] is None
    h.check("H-43 INBOX-70 inspection_inconclusive is observation-only; no host_isolated transition", inbox70)

    def inbox71():
        run_id = str(uuid.uuid4())
        h.new_run(conn1, run_id)
        launch, containment = str(uuid.uuid4()), f"sem-exec-{run_id[:8]}"
        receive_sem_event(conn1, envelope("execution.binding_established", run_id, 1, binding_payload(1)))
        receive_sem_event(conn1, envelope("harness.process_observed", run_id, 2,
                                          process_started_payload(1, launch=launch, containment=containment)))
        receive_sem_event(conn1, envelope("execution.host_isolation_resolution_applied", run_id, 3,
                                          resolution_payload(run_id, 1, launch=launch, containment=containment)))
        assert fetch_projection(acur, run_id)["dispatch_state"] == "host_isolated"
        receive_sem_event(conn1, envelope("execution.binding_established", run_id, 4, binding_payload(2)))
        proj = fetch_projection(acur, run_id)
        assert proj["dispatch_state"] == "bound" and proj["binding_epoch"] == 2
        assert proj["host_isolation_disposition_id"] is None
        _ = resolution_payload
    h.check("H-44 INBOX-71 event-driven isolation then authorized epoch-2 rebind completes the full flow", inbox71)

    print("\n== Group 9: R2-P1 seventh-event field completeness (INBOX-72..76) ==")

    def inbox72():
        # H-45 / INBOX-72 (rewritten R2-P1-FIX4, case A — refusal BEFORE
        # append): a D-03 resolution record without launch_id fails the §7.3
        # pre-append validation. No durable event is created, NO sequence is
        # allocated, and nothing is delivered to AI-PM — there is no ACK, no
        # rejection and no rollback on the AI-PM side at all. The corrected
        # D-03 record (new superseding RECORD, new resolution_id) passes the
        # precheck, and its event is appended ONCE at sequence 3 — the first
        # and only event that ever occupies that sequence — then AI-PM accepts
        # it and the projection enters host_isolated.
        run_id = str(uuid.uuid4())
        launch, containment = str(uuid.uuid4()), f"sem-exec-{run_id[:8]}"
        stream = SemStream()
        h.new_run(conn1, run_id)
        binding = envelope("execution.binding_established", run_id, 1, binding_payload(1))
        started = envelope("harness.process_observed", run_id, 2,
                           process_started_payload(1, launch=launch, containment=containment))
        assert receive_sem_event(conn1, binding) == "accepted"
        assert receive_sem_event(conn1, started) == "accepted"
        stream.append(binding)
        stream.append(started)
        assert count_rows(acur, run_id) == (2, 2, 2, "bound")
        # defective D-03 record: launch_id missing (also probe the empty-string
        # variant of D07-F01) → pre-append refusal, stream untouched
        for label, mutate in (
            ("missing launch_id", lambda p: p.pop("launch_id")),
            ("empty launch_id", lambda p: p.update(launch_id="")),
        ):
            defective = envelope("execution.host_isolation_resolution_applied", run_id, 3,
                                 resolution_payload(run_id, 1, launch=launch, containment=containment))
            mutate(defective["payload"])
            try:
                stream.append_resolution(defective, ai_pm_ack_through=2)
                raise AssertionError(f"resolution with {label} must fail the §7.3 pre-append validation")
            except SemStreamError as e:
                assert "launch_id" in str(e), str(e)
            # no durable event, no sequence allocated, nothing reached AI-PM
            assert stream.length == 2 and stream.event_at(3) is None
            assert count_rows(acur, run_id) == (2, 2, 2, "bound")
        # corrected D-03 record (new superseding record, new resolution_id):
        # the FIRST append allocates sequence 3
        corrected = envelope("execution.host_isolation_resolution_applied", run_id, 3,
                             resolution_payload(run_id, 1, launch=launch, containment=containment))
        assert corrected["event_id"] != defective["event_id"]
        assert corrected["payload"]["resolution_id"] != defective["payload"]["resolution_id"]
        stored = stream.append_resolution(corrected, ai_pm_ack_through=2)
        assert stored["execution_event_sequence"] == 3 and stream.length == 3
        # byte-identical delivery of the first formal event: accepted
        assert receive_sem_event(conn1, json.loads(json.dumps(stored))) == "accepted"
        proj = fetch_projection(acur, run_id)
        assert proj["dispatch_state"] == "host_isolated"
        assert str(proj["host_isolation_disposition_id"]) == stored["payload"]["resolution_id"]
        assert count_rows(acur, run_id) == (3, 3, 3, "host_isolated")
    h.check("H-45 INBOX-72 case A: resolution without launch_id fails pre-append validation (no event, no sequence); corrected record first-appends sequence 3", inbox72)

    def inbox73():
        # H-46 / INBOX-73 (rewritten R2-P1-FIX4, case A — refusal BEFORE
        # append): the same pre-append class as H-45 for containment_id, and
        # the D07-F03 reason family (missing/empty reason) which H-47's slot
        # used to cover — every incomplete candidate is refused BEFORE any
        # sequence is allocated, then the corrected record first-appends
        # sequence 3 exactly once and AI-PM accepts it.
        run_id = str(uuid.uuid4())
        launch, containment = str(uuid.uuid4()), f"sem-exec-{run_id[:8]}"
        stream = SemStream()
        h.new_run(conn1, run_id)
        binding = envelope("execution.binding_established", run_id, 1, binding_payload(1))
        started = envelope("harness.process_observed", run_id, 2,
                           process_started_payload(1, launch=launch, containment=containment))
        assert receive_sem_event(conn1, binding) == "accepted"
        assert receive_sem_event(conn1, started) == "accepted"
        stream.append(binding)
        stream.append(started)
        assert count_rows(acur, run_id) == (2, 2, 2, "bound")
        for label, mutate in (
            ("missing containment_id (D07-F02)", lambda p: p.pop("containment_id")),
            ("empty containment_id", lambda p: p.update(containment_id="")),
            ("missing reason (D07-F03)", lambda p: p.pop("reason", None)),
            ("empty reason", lambda p: p.update(reason="")),
        ):
            defective = envelope("execution.host_isolation_resolution_applied", run_id, 3,
                                 resolution_payload(run_id, 1, launch=launch, containment=containment))
            mutate(defective["payload"])
            try:
                stream.append_resolution(defective, ai_pm_ack_through=2)
                raise AssertionError(f"resolution with {label} must fail the §7.3 pre-append validation")
            except SemStreamError as e:
                assert "RESOLUTION_PRECHECK_FAILED" in str(e), str(e)
            assert stream.length == 2 and stream.event_at(3) is None
            assert count_rows(acur, run_id) == (2, 2, 2, "bound")
        corrected = envelope("execution.host_isolation_resolution_applied", run_id, 3,
                             resolution_payload(run_id, 1, launch=launch, containment=containment))
        assert corrected["event_id"] != defective["event_id"]
        assert corrected["payload"]["resolution_id"] != defective["payload"]["resolution_id"]
        stored = stream.append_resolution(corrected, ai_pm_ack_through=2)
        assert stored["execution_event_sequence"] == 3 and stream.length == 3
        assert receive_sem_event(conn1, json.loads(json.dumps(stored))) == "accepted"
        assert fetch_projection(acur, run_id)["dispatch_state"] == "host_isolated"
        assert count_rows(acur, run_id) == (3, 3, 3, "host_isolated")
    h.check("H-46 INBOX-73 case A: containment_id/reason failures fail pre-append validation (no event, no sequence); corrected record first-appends sequence 3", inbox73)

    def inbox74():
        # H-47 / INBOX-74 (rewritten R2-P1-FIX4, case B — rejection AFTER
        # append): a resolution whose record is complete, epoch-matched and
        # started-ACK-contiguous passes the §7.3 pre-append validation and IS
        # appended at sequence 3 — but it lists a launch_id that differs from
        # the process identity AI-PM recorded, which only AI-PM can decide.
        # AI-PM rejects it (fail-closed identity match) with a whole-
        # transaction rollback: cursor stays at 2. The appended event keeps
        # its event_id/sequence/payload — no alternative event_id can occupy
        # sequence 3, a later event is answered EVENT_SEQUENCE_GAP, and the
        # cursor never advances. With no automatic recovery, business
        # continuation uses a NEW execution_id that works from its own
        # sequence 1 while the old execution stays blocked. (The D07-F03
        # missing/empty required-field probes this slot used to cover moved to
        # the pre-append class in H-45/H-46: under the §7.3 precheck they can
        # no longer reach the stream; AI-PM-side requiredness stays covered by
        # INBOX-75.)
        run_id = str(uuid.uuid4())
        launch, containment = str(uuid.uuid4()), f"sem-exec-{run_id[:8]}"
        stream = SemStream()
        h.new_run(conn1, run_id)
        binding = envelope("execution.binding_established", run_id, 1, binding_payload(1))
        started = envelope("harness.process_observed", run_id, 2,
                           process_started_payload(1, launch=launch, containment=containment))
        assert receive_sem_event(conn1, binding) == "accepted"
        assert receive_sem_event(conn1, started) == "accepted"
        stream.append(binding)
        stream.append(started)
        # appended at sequence 3: complete record, faithful copies EXCEPT the
        # operator recorded a wrong launch — locally undecidable by the §7.3
        # pre-append validation, rejected by AI-PM's fail-closed identity match
        appended = stream.append_resolution(
            envelope("execution.host_isolation_resolution_applied", run_id, 3,
                     resolution_payload(run_id, 1, launch=str(uuid.uuid4()), containment=containment)),
            ai_pm_ack_through=2)
        assert appended["execution_event_sequence"] == 3 and stream.length == 3
        baseline = count_rows(acur, run_id)
        assert baseline == (2, 2, 2, "bound")
        try:
            receive_sem_event(conn1, json.loads(json.dumps(appended)))
            raise AssertionError("resolution listing another launch must be rejected")
        except Rejected as r:
            assert r.code == "RESOLUTION_LAUNCH_MISMATCH", r.code
        # full rollback: cursor stays 2, projection untouched
        assert count_rows(acur, run_id) == baseline
        # the rejected event KEEPS sequence 3 in the durable stream,
        # byte-identical (envelope immutability)
        kept = stream.event_at(3)
        assert kept == appended
        assert kept["event_id"] == appended["event_id"]
        assert kept["execution_event_sequence"] == 3
        assert kept["payload"] == appended["payload"]
        # a different event_id cannot re-occupy sequence 3 (SEM-side
        # single-assignment rule); the substitute is never delivered to AI-PM
        substitute = envelope("execution.host_isolation_resolution_applied", run_id, 3,
                              resolution_payload(run_id, 1, launch=launch, containment=containment))
        assert substitute["event_id"] != kept["event_id"]
        try:
            stream.append(substitute)
            raise AssertionError("sequence 3 is occupied: a substitute event must not be appended")
        except SemStreamError as e:
            assert "STREAM_SEQUENCE_TAKEN_OR_SKIPPED" in str(e), str(e)
        assert count_rows(acur, run_id) == baseline  # substitute never reached AI-PM
        # the byte-identical envelope is the only legal retry: re-enters the
        # same deterministic validation and is rejected again, cursor stays 2
        try:
            receive_sem_event(conn1, json.loads(json.dumps(kept)))
            raise AssertionError("byte-identical retry stays rejected (deterministic validation)")
        except Rejected as r:
            assert r.code == "RESOLUTION_LAUNCH_MISMATCH", r.code
        assert count_rows(acur, run_id) == baseline
        # a conformant SEM may keep appending; the later event at sequence 4
        # is answered EVENT_SEQUENCE_GAP by the blocked cursor
        later = stream.append_resolution(
            envelope("execution.host_isolation_resolution_applied", run_id, 4,
                     resolution_payload(run_id, 1, launch=launch, containment=containment,
                                        disposition="inspection_inconclusive")),
            ai_pm_ack_through=2)
        assert later["execution_event_sequence"] == 4
        try:
            receive_sem_event(conn1, json.loads(json.dumps(later)))
            raise AssertionError("later event while cursor expects 3 must be a gap")
        except Rejected as r:
            assert r.code == "EVENT_SEQUENCE_GAP", r.code
        assert count_rows(acur, run_id) == baseline
        # nothing deleted or rewritten: sequence 3 still holds the original bytes
        assert stream.length == 4 and stream.event_at(3) == kept
        # business continuation: a NEW execution_id works from its own sequence 1
        run2 = str(uuid.uuid4())
        launch2, containment2 = str(uuid.uuid4()), f"sem-exec-{run2[:8]}"
        stream2 = SemStream()
        h.new_run(conn1, run2)
        b2 = envelope("execution.binding_established", run2, 1, binding_payload(1))
        s2 = envelope("harness.process_observed", run2, 2,
                      process_started_payload(1, launch=launch2, containment=containment2))
        assert receive_sem_event(conn1, b2) == "accepted"
        assert receive_sem_event(conn1, s2) == "accepted"
        stream2.append(b2)
        stream2.append(s2)
        r2 = stream2.append_resolution(
            envelope("execution.host_isolation_resolution_applied", run2, 3,
                     resolution_payload(run2, 1, launch=launch2, containment=containment2)),
            ai_pm_ack_through=2)
        assert r2["execution_event_sequence"] == 3  # the new execution's own sequence
        assert receive_sem_event(conn1, json.loads(json.dumps(r2))) == "accepted"
        assert fetch_projection(acur, run2)["dispatch_state"] == "host_isolated"
        assert count_rows(acur, run2) == (3, 3, 3, "host_isolated")
        # the old execution stays blocked exactly where it was
        assert count_rows(acur, run_id) == baseline
        assert stream.event_at(3) == kept
    h.check("H-47 INBOX-74 case B: appended-then-rejected resolution keeps sequence 3 (no substitute event_id, later events EVENT_SEQUENCE_GAP); business continues on a new execution_id", inbox74)

    def inbox75():
        # Requiredness is disposition-independent: an inspection_inconclusive
        # event missing reason is rejected (never silently observation-only);
        # a complete inconclusive event remains observation-only (INBOX-70).
        run_id = str(uuid.uuid4())
        h.new_run(conn1, run_id)
        receive_sem_event(conn1, envelope("execution.binding_established", run_id, 1, binding_payload(1)))
        baseline = count_rows(acur, run_id)
        incomplete = envelope("execution.host_isolation_resolution_applied", run_id, 2,
                              resolution_payload(run_id, 1, disposition="inspection_inconclusive"))
        del incomplete["payload"]["reason"]
        try:
            receive_sem_event(conn1, incomplete)
            raise AssertionError("incomplete inspection_inconclusive must be rejected")
        except Rejected as r:
            assert r.code == "RESOLUTION_INCOMPLETE", r.code
        assert count_rows(acur, run_id) == baseline
        assert receive_sem_event(conn1, envelope("execution.host_isolation_resolution_applied", run_id, 2,
                                                 resolution_payload(run_id, 1, disposition="inspection_inconclusive"))) == "accepted"
        proj = fetch_projection(acur, run_id)
        assert proj["dispatch_state"] == "bound" and proj["host_isolation_disposition_id"] is None
    h.check("H-48 INBOX-75 required fields apply to every disposition; complete inconclusive stays observation-only", inbox75)

    def inbox76():
        # Exact-match rules cover launch_id and containment_id once the process
        # identity is recorded: mismatched copies reject without state change,
        # matching copies apply.
        run_id = str(uuid.uuid4())
        h.new_run(conn1, run_id)
        launch = str(uuid.uuid4())
        containment = "sem-exec-76"
        receive_sem_event(conn1, envelope("execution.binding_established", run_id, 1, binding_payload(1)))
        receive_sem_event(conn1, envelope("harness.process_observed", run_id, 2,
                                          process_started_payload(1, launch=launch, containment=containment)))
        proj = fetch_projection(acur, run_id)
        assert str(proj["launch_id"]) == launch and proj["containment_id"] == containment
        baseline = count_rows(acur, run_id)
        wrong_containment = envelope("execution.host_isolation_resolution_applied", run_id, 3,
                                     resolution_payload(run_id, 1, launch=launch, containment="other-cgroup"))
        try:
            receive_sem_event(conn1, wrong_containment)
            raise AssertionError("mismatched containment must be rejected")
        except Rejected as r:
            assert r.code == "RESOLUTION_CONTAINMENT_MISMATCH", r.code
        wrong_launch = envelope("execution.host_isolation_resolution_applied", run_id, 3,
                                resolution_payload(run_id, 1, launch=str(uuid.uuid4()), containment=containment))
        try:
            receive_sem_event(conn1, wrong_launch)
            raise AssertionError("mismatched launch must be rejected")
        except Rejected as r:
            assert r.code == "RESOLUTION_LAUNCH_MISMATCH", r.code
        assert count_rows(acur, run_id) == baseline
        assert receive_sem_event(conn1, envelope("execution.host_isolation_resolution_applied", run_id, 3,
                                                 resolution_payload(run_id, 1, launch=launch, containment=containment))) == "accepted"
        assert fetch_projection(acur, run_id)["dispatch_state"] == "host_isolated"
    h.check("H-49 INBOX-76 resolution launch/containment exact-match against recorded process identity", inbox76)

    print("\n== Group 10: R2-P1-FIX2 host-isolation fail-closed identity (INBOX-77..80) ==")

    def inbox77():
        # H-50 / INBOX-77: without a recorded process identity, a COMPLETE and
        # well-formed host_physically_isolated event must fail closed — no
        # skip-when-empty comparison, no inference. The rejection rolls the
        # whole transaction back: Inbox, observations, projection, last_event
        # pair and cursor all stay at their pre-delivery values.
        run_id = str(uuid.uuid4())
        launch, containment = str(uuid.uuid4()), f"sem-exec-{run_id[:8]}"
        h.new_run(conn1, run_id)
        receive_sem_event(conn1, envelope("execution.binding_established", run_id, 1, binding_payload(1)))
        proj = fetch_projection(acur, run_id)
        assert proj["launch_id"] is None and proj["containment_id"] is None
        baseline = count_rows(acur, run_id)
        assert baseline == (1, 1, 1, "bound")
        ev = envelope("execution.host_isolation_resolution_applied", run_id, 2,
                      resolution_payload(run_id, 1, launch=launch, containment=containment))
        try:
            receive_sem_event(conn1, ev)
            raise AssertionError("physical isolation without recorded process identity must be rejected")
        except Rejected as r:
            assert r.code == "RESOLUTION_PROCESS_IDENTITY_UNAVAILABLE", r.code
        assert count_rows(acur, run_id) == baseline
        after = fetch_projection(acur, run_id)
        assert after["launch_id"] is None and after["containment_id"] is None
        assert after["last_event_id"] is not None and str(after["last_event_id"]) != ev["event_id"]
        assert after["last_event_sequence"] == 1
    h.check("H-50 INBOX-77 physical isolation without recorded process identity rejects fail-closed", inbox77)

    def inbox78():
        # H-51 / INBOX-78: a PARTIALLY recorded process identity (launch without
        # containment, or containment without launch) is unrepresentable in the
        # data model — the DDL all-or-nothing CHECK rejects both shapes, so the
        # consumer never faces a half-identity row to "partially match". Both
        # probes roll back; the projection keeps its all-or-nothing identity.
        run_id = str(uuid.uuid4())
        h.new_run(conn1, run_id)
        receive_sem_event(conn1, envelope("execution.binding_established", run_id, 1, binding_payload(1)))
        cur = conn1.cursor()
        try:
            cur.execute("BEGIN")
            cur.execute(
                "UPDATE delivery.task_run_sem_execution SET launch_id=%s WHERE task_run_id=%s",
                (str(uuid.uuid4()), run_id),
            )
            raise AssertionError("launch-only identity must violate the process-identity CHECK")
        except pg_errors.CheckViolation:
            conn1.rollback()
        finally:
            cur.close()
        cur = conn1.cursor()
        try:
            cur.execute("BEGIN")
            cur.execute(
                "UPDATE delivery.task_run_sem_execution SET containment_id=%s WHERE task_run_id=%s",
                ("orphan-containment", run_id),
            )
            raise AssertionError("containment-only identity must violate the process-identity CHECK")
        except pg_errors.CheckViolation:
            conn1.rollback()
        finally:
            cur.close()
        proj = fetch_projection(acur, run_id)
        assert proj["launch_id"] is None and proj["containment_id"] is None
        assert count_rows(acur, run_id) == (1, 1, 1, "bound")
    h.check("H-51 INBOX-78 partial process identity is unrepresentable (DDL all-or-nothing CHECK)", inbox78)

    def inbox79():
        # H-52 / INBOX-79 (rewritten R2-P1-FIX3, scheme A): the per-execution
        # SEM event stream is emission-ordered — harness.process_observed
        # (started) is durable and ACKed BEFORE the physical-isolation
        # resolution is generated, so the resolution arrives at sequence 3
        # against an already-recorded process identity. The ORIGINAL envelope
        # (event_id, execution_id, sequence 3, payload, occurred_at,
        # schema_version) is accepted verbatim; the ONLY legal retry is the
        # identical canonical envelope, which returns duplicate. Mutating any
        # hash-relevant field (sequence included) on the same event_id is
        # IDEMPOTENCY_CONFLICT (H-54/H-55) — never a recovery path.
        run_id = str(uuid.uuid4())
        launch, containment = str(uuid.uuid4()), f"sem-exec-{run_id[:8]}"
        h.new_run(conn1, run_id)
        receive_sem_event(conn1, envelope("execution.binding_established", run_id, 1, binding_payload(1)))
        started = envelope("harness.process_observed", run_id, 2,
                           process_started_payload(1, launch=launch, containment=containment))
        assert receive_sem_event(conn1, started) == "accepted"
        proj = fetch_projection(acur, run_id)
        assert str(proj["launch_id"]) == launch and proj["containment_id"] == containment
        ev = envelope("execution.host_isolation_resolution_applied", run_id, 3,
                      resolution_payload(run_id, 1, launch=launch, containment=containment))
        assert receive_sem_event(conn1, ev) == "accepted"
        proj = fetch_projection(acur, run_id)
        assert proj["dispatch_state"] == "host_isolated"
        assert str(proj["host_isolation_disposition_id"]) == ev["payload"]["resolution_id"]
        assert str(proj["last_event_id"]) == ev["event_id"] and proj["last_event_sequence"] == 3
        assert count_rows(acur, run_id) == (3, 3, 3, "host_isolated")
        # identical canonical envelope replayed at-least-once: duplicate ACK,
        # no second observation, no projection rewrite
        duplicate = json.loads(json.dumps(ev))
        assert receive_sem_event(conn1, duplicate) == "duplicate"
        assert count_rows(acur, run_id) == (3, 3, 3, "host_isolated")
        proj_after = fetch_projection(acur, run_id)
        assert proj_after["updated_at"] == proj["updated_at"]
        assert proj_after["host_isolation_disposition_id"] == proj["host_isolation_disposition_id"]
    h.check("H-52 INBOX-79 scheme-A legal order: started precedes resolution; original envelope accepted; identical replay is duplicate", inbox79)

    def inbox80():
        # H-53 / INBOX-80: inspection_inconclusive passes the SAME binding
        # gate before its observation-only branch — wrong epoch, wrong boot,
        # wrong supervisor and missing binding all reject with a full rollback.
        # A complete, matching inconclusive event remains observation-only
        # (cursor advances, projection stays bound, disposition NULL).
        run_id = str(uuid.uuid4())
        h.new_run(conn1, run_id)
        receive_sem_event(conn1, envelope("execution.binding_established", run_id, 1, binding_payload(1)))
        baseline = count_rows(acur, run_id)
        wrong_epoch = envelope("execution.host_isolation_resolution_applied", run_id, 2,
                               resolution_payload(run_id, 9, disposition="inspection_inconclusive"))
        try:
            receive_sem_event(conn1, wrong_epoch)
            raise AssertionError("inconclusive for another epoch must be rejected")
        except Rejected as r:
            assert r.code == "RESOLUTION_IDENTITY_MISMATCH", r.code
        assert count_rows(acur, run_id) == baseline
        wrong_boot = envelope("execution.host_isolation_resolution_applied", run_id, 2,
                              resolution_payload(run_id, 1, boot="boot-OLD", disposition="inspection_inconclusive"))
        try:
            receive_sem_event(conn1, wrong_boot)
            raise AssertionError("inconclusive for another boot must be rejected")
        except Rejected as r:
            assert r.code == "RESOLUTION_IDENTITY_MISMATCH", r.code
        assert count_rows(acur, run_id) == baseline
        wrong_supervisor = envelope("execution.host_isolation_resolution_applied", run_id, 2,
                                    resolution_payload(run_id, 1, supervisor=str(uuid.uuid4()), disposition="inspection_inconclusive"))
        try:
            receive_sem_event(conn1, wrong_supervisor)
            raise AssertionError("inconclusive for another supervisor must be rejected")
        except Rejected as r:
            assert r.code == "RESOLUTION_IDENTITY_MISMATCH", r.code
        assert count_rows(acur, run_id) == baseline
        other_run = str(uuid.uuid4())
        h.new_run(conn1, other_run)
        no_binding = envelope("execution.host_isolation_resolution_applied", other_run, 1,
                              resolution_payload(other_run, 1, disposition="inspection_inconclusive"))
        try:
            receive_sem_event(conn1, no_binding)
            raise AssertionError("inconclusive without a binding must be rejected")
        except Rejected as r:
            assert r.code == "RESOLUTION_WITHOUT_BINDING", r.code
        assert count_rows(acur, other_run) == (0, 0, 0, None)
        inconclusive = envelope("execution.host_isolation_resolution_applied", run_id, 2,
                                resolution_payload(run_id, 1, disposition="inspection_inconclusive"))
        assert receive_sem_event(conn1, inconclusive) == "accepted"
        proj = fetch_projection(acur, run_id)
        assert proj["dispatch_state"] == "bound" and proj["host_isolation_disposition_id"] is None
        assert proj["last_event_sequence"] == 1  # observation-only: projection row untouched
        assert count_rows(acur, run_id) == (2, 2, 2, "bound")
    h.check("H-53 INBOX-80 inconclusive passes the binding gate (epoch/boot/supervisor/no-binding reject); complete one stays observation-only", inbox80)

    print("\n== Group 11: R2-P1-FIX3 envelope identity immutability (INBOX-81..82) ==")

    def inbox81():
        # H-54 / INBOX-81: the same event_id with a MUTATED payload is
        # IDEMPOTENCY_CONFLICT — envelope identity is immutable after the
        # event is durably accepted; no payload rewrite, no observation or
        # projection change.
        run_id = str(uuid.uuid4())
        launch, containment = str(uuid.uuid4()), f"sem-exec-{run_id[:8]}"
        h.new_run(conn1, run_id)
        receive_sem_event(conn1, envelope("execution.binding_established", run_id, 1, binding_payload(1)))
        receive_sem_event(conn1, envelope("harness.process_observed", run_id, 2,
                                          process_started_payload(1, launch=launch, containment=containment)))
        ev = envelope("execution.host_isolation_resolution_applied", run_id, 3,
                      resolution_payload(run_id, 1, launch=launch, containment=containment))
        assert receive_sem_event(conn1, ev) == "accepted"
        baseline = count_rows(acur, run_id)
        mutated = json.loads(json.dumps(ev))
        mutated["payload"]["reason"] = mutated["payload"]["reason"] + " (amended)"
        try:
            receive_sem_event(conn1, mutated)
            raise AssertionError("same event_id with changed payload must conflict")
        except Rejected as r:
            assert r.code == "IDEMPOTENCY_CONFLICT", r.code
        assert count_rows(acur, run_id) == baseline
        proj = fetch_projection(acur, run_id)
        assert proj["dispatch_state"] == "host_isolated"
    h.check("H-54 INBOX-81 same event_id with mutated payload is IDEMPOTENCY_CONFLICT", inbox81)

    def inbox82():
        # H-55 / INBOX-82: the same event_id with a MUTATED
        # execution_event_sequence is IDEMPOTENCY_CONFLICT (sequence is part
        # of the immutable envelope). A fresh event skipping the next sequence
        # is EVENT_SEQUENCE_GAP; the cursor only advances contiguously — no
        # sequence bypass, no history rewrite.
        run_id = str(uuid.uuid4())
        launch, containment = str(uuid.uuid4()), f"sem-exec-{run_id[:8]}"
        h.new_run(conn1, run_id)
        receive_sem_event(conn1, envelope("execution.binding_established", run_id, 1, binding_payload(1)))
        receive_sem_event(conn1, envelope("harness.process_observed", run_id, 2,
                                          process_started_payload(1, launch=launch, containment=containment)))
        ev = envelope("execution.host_isolation_resolution_applied", run_id, 3,
                      resolution_payload(run_id, 1, launch=launch, containment=containment))
        assert receive_sem_event(conn1, ev) == "accepted"
        baseline = count_rows(acur, run_id)
        resequenced = json.loads(json.dumps(ev))
        resequenced["execution_event_sequence"] = 4
        try:
            receive_sem_event(conn1, resequenced)
            raise AssertionError("same event_id with changed sequence must conflict")
        except Rejected as r:
            assert r.code == "IDEMPOTENCY_CONFLICT", r.code
        assert count_rows(acur, run_id) == baseline
        skip = envelope("execution.host_isolation_resolution_applied", run_id, 5,
                        resolution_payload(run_id, 1, launch=launch, containment=containment,
                                           disposition="inspection_inconclusive"))
        try:
            receive_sem_event(conn1, skip)
            raise AssertionError("sequence 5 while cursor expects 4 must be a gap")
        except Rejected as r:
            assert r.code == "EVENT_SEQUENCE_GAP", r.code
        assert count_rows(acur, run_id) == baseline
        contiguous = envelope("execution.host_isolation_resolution_applied", run_id, 4,
                              resolution_payload(run_id, 1, launch=launch, containment=containment,
                                                 disposition="inspection_inconclusive"))
        assert receive_sem_event(conn1, contiguous) == "accepted"
        proj = fetch_projection(acur, run_id)
        assert proj["dispatch_state"] == "host_isolated"  # inconclusive stays observation-only
        assert count_rows(acur, run_id) == (4, 4, 4, "host_isolated")
    h.check("H-55 INBOX-82 same event_id with mutated sequence is IDEMPOTENCY_CONFLICT; cursor stays contiguous", inbox82)


if __name__ == "__main__":
    sys.exit(main())
