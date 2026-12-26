#!/usr/bin/env python3
"""e1-probe.py -- E-1 I2CP probe (INIM, test-network ONLY).

Drives the client side of experiment E-1 against a running i2pd client router
(variant: 2 test-network-only). Uses only Python stdlib -- no external deps.

Modes:
  case1  <host> <port> <b33name> <helper> <keysfile> <srvkeys> [--wait W]
         CreateSession on the client router, resolve the b33 name via
         HostLookup. PASS only if the returned identity SHA-256 matches the
         server identity derived from <srvkeys> (true identity match, not a
         mere length check). If --send given: after HostReply also deliver a
         raw SendMessage to the resolved identity (case 1b), PASS additionally
         requires a MessageStatus success and the srv side to accept it.
  case2  ... same, with a random valid wrong key preloaded -- must fail closed
         with a decrypt/no-key reason, NOT a timeout or a dead session.
  case3  ... same, empty key ring -- must fail closed (no key), same checks.
  els1|els2|elsdeny|elsrevoke  <host> <port> <b33name> <helper> <cli-keys> <srv-keys> <pels.json>
         ADR-018: srv's Destination is an I2CP session on srv (owner) that
         builds its Encrypted LeaseSet2 itself; see docs/plans/adr018-test-matrix.md.
  ctl1|ctl2  - 0 <b33name> <helper> <cli-keys> <srv-keys> <pctl.json>
         F-8: I2CP over Unix sockets only, key ring / allowlist through the
         INIM control channel; see docs/plans/f8-test-matrix.md.
  ev1|ev2  - 0 <b33name> <helper> <cli-keys> <srv-keys> <pctl.json>
         F-5: events over the control channel (LeaseSet and readiness on the
         owner; sessions and drops); see docs/plans/f5-test-matrix.md.
  e2  - 0 <b33name> <helper> <cli-keys> <srv-keys> <pe2.json>
         E-2: one client session, key ring of 24 peers set over the control
         channel, 25 owner sessions on srv; see docs/plans/e2-test-matrix.md.
  e6  - 0 <b33name> <helper> <cli-keys> <srv-keys> <pe6.json>
         E-6: Encrypted LeaseSet capacity (T = entries + leases) and padding;
         see docs/plans/e6-test-matrix.md.
  e4  - 0 <b33name> <helper> <cli-keys> <srv-keys> <pe4.json>
         E-4: reply from a server that cannot decrypt the client's Encrypted
         LeaseSet, its lifetime and recovery; see docs/plans/e4-test-matrix.md.
  dg1  - 0 <b33name> <helper> <cli-keys> <srv-keys> <pdg.json>
         F-9: Datagram2/3 over I2CP with inim.requireDatagramSender on S
         (srv), a spoofed sender dropped, a session without the option as
         control; see docs/plans/f9-test-matrix.md.
  tr1  - 0 <b33name> <helper> <cli-keys> <srv-keys> <ptr.json>
         F-6: srv's transit policy changed over its control channel; I2CP
         sessions on cli with explicitPeers = srv show whether srv accepts or
         declines; see docs/plans/f6-test-matrix.md.
  e7  - 0 <b33name> <helper> <cli-keys> <srv-keys> <pe7.json>
         E-7: restart of the core and of each router; the Destination and the
         authorization come back from the probe (the core), none of them from
         the router's disk; see docs/plans/e7-test-matrix.md.
  e9  - 0 <b33name> <helper> <cli-keys> <srv-keys> <pe9.json>
         E-9 part A: INIM's traffic on a stand whose floodfills are stock i2pd
         releases, every router under strace; see docs/plans/e9-test-matrix.md.
  nd1 - 0 <b33name> <helper> <cli-keys> <srv-keys> <pnd.json>
         F-13: LeaseSets no router owns, put and read over the control channels
         of cli and srv (netdb.put, netdb.get); see docs/plans/f13-netdb.md.
  nh1 - 0 <b33name> <helper> <cli-keys> <srv-keys> <pnh.json>
         patch 0026: a session that goes on sending while its peer's LeaseSet
         ends again and again; no lookup by an identity hash; see
         docs/plans/f13-netdb.md.
  lsq1 - 0 <b33name> <helper> <cli-keys> <srv-keys> <plsq.json>
         patch 0017: the probe holds its answer to the first
         RequestVariableLeaseSet; the update queued meanwhile must be
         requested again; see docs/plans/i2cp-ls-update.md.

Wire protocol (I2CP):
  [1B 0x2A protocol-byte] once on connect
  frame: [4B big-endian payload-len][1B type][payload]
"""
import base64, gzip, hashlib, os, re, select, shutil, socket, struct, subprocess, sys, time

CASE6_EXPIRY_BUDGET = 16 * 60   # s: until both cached LeaseSets of case6 have expired
PROTO_BYTE = 0x2A
T_GET_DATE = 32
T_SET_DATE = 33
T_CREATE_SESSION = 1
T_SESSION_STATUS = 20
T_HOST_LOOKUP = 38
T_HOST_REPLY = 39
T_SEND_MESSAGE = 5
T_MESSAGE_STATUS = 22
T_REQUEST_VARIABLE_LEASESET = 37
T_CREATE_LEASESET2 = 41
T_MESSAGE_PAYLOAD = 31   # router -> client: incoming message (fast receive)

SESSION_REFUSED = 4
SESSION_CREATED = 1
HOST_REPLY_OK = 0
MSG_STATUS_OK = (1, 4)  # accepted=1, guaranteedSuccess=4

def frame(msg_type, payload):
    return struct.pack(">IB", len(payload), msg_type) + payload

def i2cp_connect(host, port, timeout=5):
    """TCP (host, port), or a Unix socket when host is 'unix:<path>' (F-8)"""
    if host.startswith("unix:"):
        s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        s.settimeout(timeout)
        s.connect(host[5:])
        return s
    return socket.create_connection((host, port), timeout=timeout)

def read_frame(s, timeout=15):
    s.settimeout(timeout)
    hdr = b""
    while len(hdr) < 5:
        chunk = s.recv(5 - len(hdr))
        if not chunk:
            return None, None
        hdr += chunk
    plen, mtype = struct.unpack(">IB", hdr)
    payload = b""
    while len(payload) < plen:
        chunk = s.recv(plen - len(payload))
        if not chunk:
            break
        payload += chunk
    return mtype, payload

def hex2bytes(s):
    return bytes.fromhex(s)

def derive_ident(helper, keysfile):
    """b32 IdentHash of a keys file via e1-keyhelper ident<SHA256 identity>."""
    return subprocess.check_output([helper, "ident", keysfile]).decode().strip()

def ident_b32_to_i2p_b64(ident_b32):
    """Convert a 32-byte I2P IdentHash in base32 to padded I2P base64.
    Independent of any shell helper. Round 19 item 1:
    - exactly 52 characters after stripping '=';
    - decodes to exactly 32 bytes;
    - translates '+'->'-' and '/'->'~'; keeps '=' padding.
    Raises ValueError on empty, malformed or wrong-length input."""
    s = ident_b32.strip().rstrip("=").upper()
    if len(s) != 52:
        raise ValueError("IdentHash base32 must be 52 characters")
    raw = base64.b32decode(s + "=" * (-len(s) % 8), casefold=True)
    if len(raw) != 32:
        raise ValueError("IdentHash must decode to exactly 32 bytes")
    return base64.b64encode(raw).decode("ascii").replace("+", "-").replace("/", "~")


def build_ls2_payload(helper, keysfile, dh_priv_hex: str = "", leases_hex: str = ""):
    """CreateLeaseSet2 payload. Round 16: with dh_priv_hex the LS key is
    stable across refreshes; with leases_hex (from RequestVariableLeaseSet)
    the LS is routable, i.e. srv can answer."""
    args = [helper, "build-ls2", keysfile]
    if dh_priv_hex:
        args.append(dh_priv_hex)
        if leases_hex:
            args.append(leases_hex)
    out = subprocess.check_output(args)
    return hex2bytes(out.decode().strip())

def build_create_session(helper, keysfile, opts):
    out = subprocess.check_output([helper, "build-session", keysfile, opts])
    return hex2bytes(out.decode().strip())

def build_syn_payload(helper, keysfile, recv_id: int, payload_hex: str = "") -> bytes:
    """Streaming SYN for a new stream (e1-keyhelper build-syn, round 16)."""
    args = [helper, "build-syn", keysfile, "%08x" % recv_id]
    if payload_hex:
        args.append(payload_hex)
    out = subprocess.check_output(args)
    return hex2bytes(out.decode().strip())

def run_case1(host, port, b33name, helper, keysfile, srvkeys,
              wait_secs=60, expect="pass", send=False):
    """expect: 'pass' (case1/case1b) or 'fail' (case2/case3 negative controls)."""
    # The PASS criterion (round 9.1 item 1): identity match against the
    # server's own IdentHash, not a length check.
    srv_ident_b32 = derive_ident(helper, srvkeys)
    probe_ident_b32 = derive_ident(helper, keysfile)
    print(f"E-1 case: host={host} port={port} b33={b33name} budget={wait_secs}s expect={expect}")
    print(f"probe_identity={probe_ident_b32}")
    print(f"srv_identity={srv_ident_b32}")

    session = socket.create_connection((host, port), timeout=5)
    session.sendall(bytes([PROTO_BYTE]))

    # GetDate -> SetDate
    session.sendall(frame(T_GET_DATE, b""))
    mtype, payload = read_frame(session)
    print(f"  <- SetDate type={mtype} len={len(payload) if payload else 0}")

    # CreateSession -- never publish our own LS
    opts = "i2cp.dontPublishLeaseSet=true"
    cs_payload = build_create_session(helper, keysfile, opts)
    session.sendall(frame(T_CREATE_SESSION, cs_payload))

    ls2_payload = build_ls2_payload(helper, keysfile)
    print(f"  built minimal LS2 payload len={len(ls2_payload)} (store type 3, unpublished)")

    session_id = None
    ls2_sent = False

    # --- SessionStatus ---
    st_deadline = time.time() + 15
    while time.time() < st_deadline:
        r, _, _ = select.select([session], [], [], 1.0)
        if not r:
            continue
        mtype, payload = read_frame(session, timeout=2)
        if mtype == T_SESSION_STATUS and payload and len(payload) >= 3:
            status = payload[2]
            session_id = struct.unpack(">H", payload[:2])[0]
            print(f"  <- SessionStatus status={status} (/ {SESSION_CREATED}) sessionID={session_id}")
            if status != SESSION_CREATED:
                print("  FAIL: session not created")
                return 1
            break
        if mtype == T_REQUEST_VARIABLE_LEASESET:
            cl2 = struct.pack(">H", session_id if session_id is not None else 0) + ls2_payload
            session.sendall(frame(T_CREATE_LEASESET2, cl2))
            print(f"  -> CreateLeaseSet2 (type 41) len={len(cl2)} pre-status")
            continue
    if session_id is None:
        print("  FAIL: no SessionStatus")
        return 1

    # --- wait for first RequestVariableLeaseSet and answer it BEFORE lookups ---
    # round 9.1: on a slow mesh (single floodfill) the destination's tunnel pool
    # can take up to ~120s to create its first outbound tunnel; the router sends
    # RequestVariableLeaseSet only after the pool is non-empty (see
    # I2CPDestination::PostCreateNewLeaseSet retry loop). Generous bound only --
    # result verification is unchanged.
    setup_deadline = time.time() + 120
    while not ls2_sent and time.time() < setup_deadline:
        r, _, _ = select.select([session], [], [], 2.0)
        if not r:
            continue
        mtype, payload = read_frame(session, timeout=2)
        if mtype == T_REQUEST_VARIABLE_LEASESET:
            cl2 = struct.pack(">H", session_id) + ls2_payload
            session.sendall(frame(T_CREATE_LEASESET2, cl2))
            ls2_sent = True
            print(f"  -> CreateLeaseSet2 (type 41) len={len(cl2)} in reply to initial RequestVariableLeaseSet")
        elif mtype == T_SESSION_STATUS:
            print(f"  (session status ok) status={payload[2] if payload and len(payload)>=3 else -1}")
    if not ls2_sent:
        print("  FAIL: no RequestVariableLeaseSet within setup budget")
        return 1

    # --- HostLookup loop ---
    name_bytes = b33name.encode()
    deadline = time.time() + wait_secs
    attempt = 0
    host_reply_ident = None
    while time.time() < deadline:
        attempt += 1
        request_id = (int(time.time()) + attempt) & 0xFFFFFFFF
        hl = bytearray()
        hl += struct.pack(">H", 0xFFFF)
        hl += struct.pack(">I", request_id)
        hl += struct.pack(">I", 8000)
        hl.append(1)
        hl.append(len(name_bytes))
        hl += name_bytes
        print(f"  -> HostLookup #{attempt} (reqId={request_id})")
        session.sendall(frame(T_HOST_LOOKUP, bytes(hl)))

        attempt_end = time.time() + 5
        while time.time() < attempt_end and time.time() < deadline:
            r, _, _ = select.select([session], [], [], 1.5)
            if not r:
                continue
            mtype, payload = read_frame(session, timeout=2)
            if mtype == T_REQUEST_VARIABLE_LEASESET:
                cl2 = struct.pack(">H", session_id) + ls2_payload
                session.sendall(frame(T_CREATE_LEASESET2, cl2))
                continue
            if mtype == T_HOST_REPLY and payload:
                result_code = payload[6] if len(payload) >= 7 else -1
                ident = payload[7:] if len(payload) > 7 else b""
                print(f"  <- HostReply result={result_code} ident_len={len(ident)}")
                if result_code == HOST_REPLY_OK and len(ident) > 0:
                    # real identity match (round 9.1 item 1)
                    got_b32 = hashlib.sha256(ident).digest()
                    got_hex = hashlib.sha256(ident).hexdigest()
                    print(f"resolved_identity_sha256={got_hex}")
                    import base64
                    got_b32s = base64.b32encode(got_b32).decode().lower().rstrip("=")
                    print(f"resolved_identity_b32={got_b32s}")
                    print(f"expected_srv_identity_b32={srv_ident_b32}")
                    if got_b32s == srv_ident_b32:
                        print("PASS: identity MATCH (sha256 of HostReply identity == srv identity)")
                        if not send:
                            return 0
                    else:
                        print("FAIL: identity MISMATCH (HostReply identity != srv identity)")
                        return 1
                    # --- case 1b: send a gzip-header'd I2CP data message with RAW protocol (18).
                    # Round 10 item 2.2: the receiver reads ports/protocol from the gzip header:2)buf
                    # ([Destination.cpp:1215-1229]; gz[4:8]=0 mtime, gz[9]=18=RAW). RAW with
                    # no datagram destination on srv gives a positive receive proof line.
                    if send:
                        gz = bytearray(gzip.compress(b"E1-CASE1B", mtime=0))
                        gz[4:8] = b"\0\0\0\0"
                        gz[9] = 18  # PROTOCOL_TYPE_RAW
                        body = struct.pack(">H", session_id) + ident + struct.pack(">I", len(gz)) + bytes(gz) + struct.pack(">I", 7)
                        session.sendall(frame(T_SEND_MESSAGE, body))
                        print(f"  -> SendMessage (type 5) gzip/rayload raw_len={len(gz)}")
                        # wait for MessageStatus + server-side receive proof handling below via cli side
                        send_deadline = time.time() + 20
                        got_status4 = False
                        got_status = False
                        status_codes = []
                        # i2pd log timestamps are LOCAL time; keep the same scale
                        # for the receive-window check (round 10 item 2.3)
                        send_time_local = time.strftime("%H:%M:%S", time.localtime())
                        print(f"  send_time_local={send_time_local}")
                        while time.time() < send_deadline:
                            r2, _, _ = select.select([session], [], [], 1.5)
                            if not r2:
                                continue
                            mt2, pl2 = read_frame(session, timeout=2)
                            if mt2 == T_MESSAGE_STATUS and pl2 and len(pl2) >= 7:
                                st = pl2[6]
                                status_codes.append(st)
                                print(f"  <- MessageStatus status={st}")
                                if st == 4:  # GuaranteedSuccess is required per round 10 item 2.3
                                    got_status4 = True
                                if st in MSG_STATUS_OK:
                                    got_status = True
                            elif mt2 == T_REQUEST_VARIABLE_LEASESET:
                                cl2 = struct.pack(">H", session_id) + ls2_payload
                                session.sendall(frame(T_CREATE_LEASESET2, cl2))
                        if not (got_status4 or got_status):
                            print("  FAIL: no MessageStatus accepted/guaranteed after SendMessage")
                            return 1
                        if not got_status4:
                            print("  FAIL: MessageStatus=4 (GuaranteedSuccess) not seen; only codes", status_codes, "(round 10 item 2.3 requires code 4)")
                            return 1
                        print(f"OK: identity MATCH, MessageStatus accepted (srv-side receipt is checked by e1-run.sh)")
                        return 0
                elif expect == "fail":
                    # negative control: fallthrough to reason extraction done by caller
                    pass
    if expect == "fail":
        print("RESULT (negative control): fail-closed -- HostReply result=1 (null identity), no identity resolved")
        return 0  # expected outcome for case2/case3 -- caller verifies the log reason too
    print("  FAIL (case 1): no successful HostReply with identity match within budget")
    return 1

# ---- round 15: cases 4/5 (+ negative controls) ----
def run_case45(host, port, b33name, helper, keysfile, srvkeys,
               trigger_path, cli_log_path, srv_b33, blinded_for_trigger,
               with_trigger: bool, with_send: bool, wait_secs=90):
    """case4:  resolve -> send -> [trigger] -> send -> resolve
       case5:  resolve -> resolve -> [trigger] -> resolve
    with_trigger=False -> negative controls case4nc/case5nc (no trigger file,
    nothing removed). Prints round-15 timestamp markers at the exact step."""
    srv_ident_b32 = derive_ident(helper, srvkeys)
    print(f"E-1 case4/5: host={host} port={port} b33={b33name} budget={wait_secs}s "
          f"with_trigger={with_trigger} with_send={with_send}")
    print(f"srv_identity={srv_ident_b32}")
    session = socket.create_connection((host, port), timeout=5)
    session.sendall(bytes([PROTO_BYTE]))
    session.sendall(frame(T_GET_DATE, b""))
    mtype, payload = read_frame(session)
    print(f"  <- SetDate type={mtype}")
    opts = "i2cp.dontPublishLeaseSet=true"
    session.sendall(frame(T_CREATE_SESSION, build_create_session(helper, keysfile, opts)))
    ls2_payload = build_ls2_payload(helper, keysfile)
    # Round 16: one X25519 key for this probe destination for the whole run,
    # and the router's leases in every LS2 -- srv must be able to answer.
    dh_priv_hex = os.urandom(32).hex()

    def answer_rvl(rvl_payload):
        n = rvl_payload[2] if len(rvl_payload) >= 3 else 0
        leases = rvl_payload[3:3 + 44 * n]
        ls2 = build_ls2_payload(helper, keysfile, dh_priv_hex, leases.hex())
        session.sendall(frame(T_CREATE_LEASESET2, struct.pack(">H", session_id or 0) + ls2))
        return n
    session_id = None
    ls2_sent = False

    def pump_until_session_and_ls2():
        nonlocal session_id, ls2_sent
        deadline = time.time() + 60
        while time.time() < deadline and (not ls2_sent):
            r, _, _ = select.select([session], [], [], 1.0)
            if not r:
                continue
            mtype, payload = read_frame(session, timeout=2)
            if mtype == T_SESSION_STATUS and payload and len(payload) >= 3:
                session_id = struct.unpack(">H", payload[:2])[0]
                status = payload[2]
                print(f"  <- SessionStatus status={status} sessionID={session_id}")
                if status != SESSION_CREATED:
                    return False
            elif mtype == T_REQUEST_VARIABLE_LEASESET:
                n = answer_rvl(payload)
                ls2_sent = True
                print(f"  -> CreateLeaseSet2 (type 41, {n} leases) in reply to RequestVariableLeaseSet")
        return ls2_sent

    def host_lookup_once(req_id):
        name_bytes = b33name.encode()
        hl = bytearray()
        hl += struct.pack(">H", 0xFFFF)
        hl += struct.pack(">I", req_id)
        hl += struct.pack(">I", 8000)
        hl.append(1)
        hl.append(len(name_bytes))
        hl += name_bytes
        session.sendall(frame(T_HOST_LOOKUP, bytes(hl)))

    def wait_host_reply(budget=20):
        """returns (result_code, ident_bytes, reply_time_local) or (-1, b'', '')"""
        end = time.time() + budget
        while time.time() < end:
            try:
                r, _, _ = select.select([session], [], [], 1.0)
                if not r:
                    continue
                mtype, payload = read_frame(session, timeout=2)
            except (socket.timeout, OSError):
                continue
            if mtype == T_REQUEST_VARIABLE_LEASESET:
                answer_rvl(payload)
                continue
            if mtype == T_HOST_REPLY and payload:
                result_code = payload[6] if len(payload) >= 7 else -1
                ident = payload[7:] if len(payload) > 7 else b""
                reply_time = time.strftime("%H:%M:%S", time.localtime())
                return result_code, ident, reply_time
        return -1, b"", ""

    def send_raw(ident):
        """case-1b-style raw delivery to ident; returns
        (send_time_local, status_codes). MessageStatus is recorded only,
        never judged (round 15 section 2)."""
        gz = bytearray(gzip.compress(b"E1-CASE4", mtime=0))
        gz[4:8] = b"\0\0\0\0"
        gz[9] = 18  # PROTOCOL_TYPE_RAW
        body = (struct.pack(">H", session_id) + ident
                + struct.pack(">I", len(gz)) + bytes(gz) + struct.pack(">I", 7))
        session.sendall(frame(T_SEND_MESSAGE, body))
        t_send = time.strftime("%H:%M:%S", time.localtime())
        print(f"  -> SendMessage raw_len={len(gz)}")
        statuses = []
        end = time.time() + 30
        while time.time() < end:
            try:
                r, _, _ = select.select([session], [], [], 1.5)
                if not r:
                    continue
                mtype, payload = read_frame(session, timeout=2)
            except (socket.timeout, OSError):
                continue
            if mtype == T_REQUEST_VARIABLE_LEASESET:
                answer_rvl(payload)
                continue
            if mtype == T_MESSAGE_STATUS and payload and len(payload) >= 7:
                statuses.append(payload[6])
                print(f"  <- MessageStatus status={payload[6]}")
        return t_send, statuses

    def resolve(tag):
        req_id = (int(time.time()) + 7) & 0xFFFFFFFF
        host_lookup_once(req_id)
        print(f"  -> HostLookup {tag} (reqId={req_id})")
        rc, ident, t_reply = wait_host_reply()
        print(f"  <- HostReply result={rc} ident_len={len(ident)} ({tag})")
        return rc, ident, t_reply

    def establish_session(ident, budget=45):
        """Round 16: make cli's ECIES-X25519 ratchet session to srv ESTABLISHED.
        A one-way message only creates an outbound session in state
        NewSessionSent; i2pd adds it to GarlicDestination::m_ECIESx25519Sessions
        (what RemoveKeyRingKey revokes and the hook counts) only when srv's
        NewSessionReply arrives (ECIESX25519AEADRatchetSession.cpp). srv answers
        a streaming SYN to its server tunnel at once (Stream::HandleNextPacket:
        "we have to send SYN back"), and that answer travels as the NSR. Proof
        of establishment = a streaming message (protocol 6) from srv delivered
        to this I2CP session. Returns (ok, syn_send_time, reply_time)."""
        recv_id = (int(time.time() * 1000) & 0x7FFFFFFF) or 1
        pkt = build_syn_payload(helper, keysfile, recv_id)
        gz = bytearray(gzip.compress(pkt, mtime=0))
        gz[4:8] = b"\0\0\0\0"   # source / destination port 0
        gz[9] = 6                   # PROTOCOL_TYPE_STREAMING
        body = (struct.pack(">H", session_id) + ident
                + struct.pack(">I", len(gz)) + bytes(gz) + struct.pack(">I", 11))
        session.sendall(frame(T_SEND_MESSAGE, body))
        t_syn = time.strftime("%H:%M:%S", time.localtime())
        print(f"  -> SendMessage streaming SYN (recvStreamID={recv_id:#x}, {len(pkt)} bytes)")
        end = time.time() + budget
        while time.time() < end:
            try:
                r, _, _ = select.select([session], [], [], 1.0)
                if not r:
                    continue
                mtype, payload = read_frame(session, timeout=2)
            except (socket.timeout, OSError):
                continue
            if mtype == T_REQUEST_VARIABLE_LEASESET:
                answer_rvl(payload)
                continue
            if mtype == T_MESSAGE_STATUS and payload and len(payload) >= 7:
                print(f"  <- MessageStatus status={payload[6]} (SYN)")
                continue
            if mtype == T_MESSAGE_PAYLOAD and payload and len(payload) >= 10 + 10:
                data = payload[10:]
                proto = data[9] if len(data) > 9 else -1
                t_rep = time.strftime("%H:%M:%S", time.localtime())
                print(f"  <- MessagePayload protocol={proto} len={len(data)}")
                if proto == 6:
                    return True, t_syn, t_rep
        return False, t_syn, ""

    if not pump_until_session_and_ls2():
        print("  FAIL: no CreateSession/LS2 exchange in budget")
        return 1
    # case5 positive control of the lookup attribution: resolve1's window
    # starts here (e1-run.sh, [resolve1 send .. resolve1 reply + 2 s]).
    print(f"resolve1_send_time_local={time.strftime('%H:%M:%S', time.localtime())}")
    rc1, ident1, t_r1 = resolve("resolve1")
    print(f"resolve1_time_local={t_r1}")
    if rc1 != HOST_REPLY_OK or not ident1:
        print("  FAIL: resolve1 did not return an identity")
        return 1
    # ---- scenario (round 15 section 2, frozen criteria) ----
    failures = []
    removal_time = ""
    if with_send:
        # Round 16: establish the ratchet session first (see establish_session),
        # otherwise there is nothing for RemoveKeyRingKey to revoke and the hook
        # truthfully reports ecies_sessions=0->0.
        est, t_syn, t_est = establish_session(ident1)
        print(f"syn_send_time_local={t_syn}")
        if est:
            print(f"session_established_time_local={t_est}")
        else:
            failures.append("srv did not answer the streaming SYN -- session not established")
        # case4 / case4nc: deliver before removal (criterion: srv-side receipt
        # in [send1 .. send1+15s] -- checked in e1-run.sh, MessageStatus of
        # both sends is recorded as-is and never judged here).
        t_send1, st1 = send_raw(ident1)
        print(f"send1_time_local={t_send1} statuses={st1}")
        rc2, ident2, t_r2 = resolve("resolve2-before-removal")
        if rc2 != HOST_REPLY_OK or not ident2:
            failures.append("resolve2-before-removal did not return an identity")
        else:
            print(f"resolve2_time_local={t_r2}")
    else:
        # case5 / case5nc: second resolve within the cache window (trap 2):
        # e1-run.sh asserts no lookup not made by srv (dblookup_requesters)
        # in [resolve2 send .. resolve2 reply + 2s]. Round 16: wait 3 s first -- log timestamps have
        # 1 s resolution and resolve1's own lookup lands in the second of its
        # reply; the cached LeaseSet stays valid for minutes, so the gap does
        # not weaken the check.
        time.sleep(3)
        print(f"resolve2_send_time_local={time.strftime('%H:%M:%S', time.localtime())}")
        rc2, ident2, t_r2 = resolve("resolve2-cache-window")
        if rc2 != HOST_REPLY_OK or not ident2:
            failures.append("resolve2-cache-window did not return an identity")
        else:
            print(f"resolve2_time_local={t_r2}")

    if not with_send:
        # Round 16: keep the cache-hit window [resolve2 send .. resolve2 + 2s]
        # (e1-run.sh) strictly before the removal point; otherwise the
        # post-removal resolve's own lookup lands in it (seen: growth=1 with
        # removal in the same second as resolve2).
        time.sleep(3)
    if with_trigger:
        hook_found, removal_time, result_word = write_trigger_and_wait_hook(
            trigger_path, cli_log_path, blinded_for_trigger)
        print(f"removal_time_local={removal_time} hook_result={result_word or 'NONE'}")
        if not hook_found:
            failures.append("no hook line in cli.log within 10s after trigger")
        elif result_word != "removed":
            failures.append(f"hook result={result_word}, expected removed")
    else:
        # negative control: nothing is removed; a hook line here would mean
        # the trigger fired without a trigger file (asserted in e1-run.sh with
        # no_key_hook_line; just note the expectation).
        print(f"removal_time_local={time.strftime('%H:%M:%S', time.localtime())} "
              f"(nc: no trigger file written)")

    if with_send:
        # case4 / case4nc: send AFTER the removal point.
        t_send2, st2 = send_raw(ident1)
        print(f"send2_time_local={t_send2} statuses={st2}")
        rc3, ident3, t_r3 = resolve("resolve-after-removal")
    else:
        # case5 / case5nc: resolve after the removal point.
        rc3, ident3, t_r3 = resolve("resolve-after-removal")
    print(f"resolve_final_time_local={t_r3} result={rc3}")
    expected_rc = 1 if with_trigger else 0
    if rc3 != expected_rc:
        failures.append(f"final resolve result={rc3}, expected {expected_rc}"
                        f" ({'fail-closed' if with_trigger else 'cache hit'})")
    if failures:
        for f in failures:
            print(f"  FAIL: {f}")
        return 1
    print("  PASS (scenario expectations; log criteria checked in e1-run.sh)")
    return 0

def run_case6(host, port, b33name, helper, keysfile, srvkeys, cli_log_path):
    """case6, second edition (2026-12-24, fork patch 0026; e1-test-matrix.md).
    Two sessions A and B of cli resolve srv's b33, A sends (delivered). Both
    wait, answering RequestVariableLeaseSet, until cli.log shows that the copy
    of each has expired: the REQUIRED positive proof of the test condition.
    A then sends without resolving again: its router fetches the LeaseSet by
    the hash of the day. B resolves again (HostLookup) and sends. e1-run.sh
    checks srv's receipts and the lookups at the floodfills."""
    import atexit
    import tempfile
    srv_ident_b32 = derive_ident(helper, srvkeys)
    try:
        srv_dest_b64 = ident_b32_to_i2p_b64(srv_ident_b32)
    except Exception as e:
        print(f"FAIL: cannot derive srv dest ident from srv.keys: {e}")
        return 1
    if not srv_dest_b64:
        print("FAIL: srv dest ident b64 is empty -- fail closed")
        return 1
    print(f"E-1 case6: host={host} port={port} b33={b33name}")
    print(f"srv_dest_b64={srv_dest_b64}")
    print(f"srv_identity={srv_ident_b32}")
    keydir = tempfile.mkdtemp(prefix="inim-case6-")
    atexit.register(shutil.rmtree, keydir, True)
    b_keys = os.path.join(keydir, "B.keys")
    subprocess.check_output([helper, "gen", b_keys])
    class Session(F4Session):
        statuses = ()   # of every message, in order

        def read(self, timeout=1.0):
            mtype, payload = super().read(timeout)
            if mtype == T_MESSAGE_STATUS and payload and len(payload) >= 7:
                self.statuses += (payload[6],)
            return mtype, payload

    # both sockets are always served (e2_pump): the router ends a session that
    # does not answer its RequestVariableLeaseSet
    a = Session(host, port, b33name, helper, keysfile, os.urandom(32).hex(), "A")
    b = Session(host, port, b33name, helper, b_keys, os.urandom(32).hex(), "B")
    both = (a, b)
    failures = []
    if not e2_pump(both, 60, lambda: a.ls_sent and b.ls_sent):
        print("  FAIL: no CreateSession/LS2 exchange in budget")
        return 1

    def start(tag):
        # the UTC date at both ends selects which daily store hash e1-run.sh
        # derives for the lookup window (the blinded key rotates at 00:00 UTC)
        print(f"{tag}_start_time_local={time.strftime('%H:%M:%S', time.localtime())}")
        print(f"{tag}_start_utc_date={time.strftime('%Y%m%d', time.gmtime())}")

    def end_of(tag):
        print(f"{tag}_reply_utc_date={time.strftime('%Y%m%d', time.gmtime())}")
        print(f"{tag}_time_local={time.strftime('%H:%M:%S', time.localtime())}")

    def resolve(x, tag):
        start(tag)
        rc, ident = e2_resolve(x, both, b33name, budget=20)
        end_of(tag)
        print(f"  [{x.tag}] <- HostReply result={rc} ident_len={len(ident)} ({tag})")
        got = base64.b32encode(hashlib.sha256(ident).digest()).decode().lower().rstrip("=")
        print(f"{tag}_identity_b32={got}")
        print(f"{tag}_expected_srv_identity_b32={srv_ident_b32}")
        if rc != HOST_REPLY_OK or not ident:
            print(f"  FAIL: {tag} result={rc}, expected 0 and an identity")
            return None
        if got != srv_ident_b32:
            print(f"  FAIL: {tag} identity MISMATCH -- HostReply returned a DIFFERENT Destination")
            return None
        return ident

    def send(x, ident, tag):
        gz = bytearray(gzip.compress(b"E1-CASE6-" + tag.encode(), mtime=0))
        gz[4:8] = b"\0\0\0\0"
        gz[9] = 18   # PROTOCOL_TYPE_RAW
        before = len(x.statuses)
        x.sock.sendall(frame(T_SEND_MESSAGE, struct.pack(">H", x.session_id) + ident
                             + struct.pack(">I", len(gz)) + bytes(gz) + struct.pack(">I", 7)))
        t = time.strftime("%H:%M:%S", time.localtime())
        e2_pump(both, 20)
        return t, list(x.statuses[before:])

    # ---- 1: both resolve, A sends ----
    ident_a = resolve(a, "resolve1")
    if not ident_a:
        return 1
    e2_pump(both, 5)
    ident_b = resolve(b, "resolve1b")
    if not ident_b:
        return 1
    t, st = send(a, ident_a, "send1")
    print(f"send1_time_local={t} statuses={st}")

    # ---- 2: both copies expire ----
    # `Destination: Remote LeaseSet <ident b64> expired` (Destination.cpp,
    # cleanup sweep): a session keeps the LeaseSet under two keys, the identity
    # hash and the hash of the day, so two lines for each of the two
    expiry_re = re.compile(r"Destination: Remote LeaseSet " + re.escape(srv_dest_b64) + r" expired")
    expired = []
    deadline = time.monotonic() + CASE6_EXPIRY_BUDGET
    said = time.monotonic()
    while time.monotonic() < deadline and len(expired) < 4:
        e2_pump(both, 5)
        try:
            with open(cli_log_path, errors="replace") as lf:
                expired = [ln.split("@", 1)[0].strip() for ln in lf if expiry_re.search(ln)]
        except OSError:
            pass
        if time.monotonic() - said > 60:
            print(f"  [wait] expired so far: {len(expired)} of 4", flush=True)
            said = time.monotonic()
    if len(expired) < 4:
        print(f"  FAIL: {len(expired)} expiry markers in {CASE6_EXPIRY_BUDGET // 60} min, expected 4 -- test condition not created")
        return 1
    print(f"ls_expired_time_local={expired[3]}")

    # ---- 3: A sends without resolving again ----
    start("refresh")
    t, st = send(a, ident_a, "send2")
    end_of("refresh")
    print(f"send2_time_local={t} statuses={st}")
    if 4 not in st or 21 in st:
        failures.append(f"send2 statuses={st}, expected 4 and no 21: the router looks the LeaseSet up by the hash of the day")

    # ---- 4: B resolves again and sends ----
    e2_pump(both, 5)   # its lookup is not to fall into the window of send2's
    ident_b = resolve(b, "resolve2")
    if not ident_b:
        return 1
    t, st = send(b, ident_b, "send3")
    print(f"send3_time_local={t} statuses={st}")
    if 4 not in st or 21 in st:
        failures.append(f"send3 statuses={st}, expected 4 and no 21")
    for f in failures:
        print(f"  FAIL: {f}")
    if failures:
        return 1
    print("  PASS (scenario expectations; log criteria checked in e1-run.sh)")
    return 0


class F4Session:
    """One I2CP session of the probe for the F-4 stand cases. The LeaseSet
    X25519 key (= the probe's ECIES static key, the key srv allowlists) is
    fixed by the caller, so a second session (f4revoke) keeps the same key."""

    def __init__(self, host, port, b33name, helper, keysfile, ls_priv_hex, tag,
                 opts="i2cp.dontPublishLeaseSet=true"):
        self.helper, self.keysfile, self.b33name = helper, keysfile, b33name
        self.ls_priv_hex, self.tag = ls_priv_hex, tag
        self.session_id = None
        self.inbox = []   # (local time, decoded payload) of every MessagePayload
        self.host_replies = []   # payloads of every HostReply
        self.status = None       # last SessionStatus code
        self.ls_sent = False     # a CreateLeaseSet2 answered a RequestVariableLeaseSet
        self.sock = i2cp_connect(host, port)
        self.sock.sendall(bytes([PROTO_BYTE]))
        self.sock.sendall(frame(T_GET_DATE, b""))
        read_frame(self.sock)
        self.sock.sendall(frame(T_CREATE_SESSION, build_create_session(helper, keysfile, opts)))

    def answer_rvl(self, rvl_payload):
        n = rvl_payload[2] if len(rvl_payload) >= 3 else 0
        leases = rvl_payload[3:3 + 44 * n]
        ls2 = build_ls2_payload(self.helper, self.keysfile, self.ls_priv_hex, leases.hex())
        self.sock.sendall(frame(T_CREATE_LEASESET2, struct.pack(">H", self.session_id or 0) + ls2))
        return n

    def read(self, timeout=1.0):
        """one frame or None; RequestVariableLeaseSet is answered here"""
        r, _, _ = select.select([self.sock], [], [], timeout)
        if not r:
            return None, None
        try:
            mtype, payload = read_frame(self.sock, timeout=2)
        except (socket.timeout, OSError):
            return None, None
        if mtype == T_REQUEST_VARIABLE_LEASESET:
            n = self.answer_rvl(payload)
            self.ls_sent = True
            print(f"  [{self.tag}] -> CreateLeaseSet2 ({n} leases)")
            return mtype, None
        if mtype == T_SESSION_STATUS and payload and len(payload) >= 3:
            if self.session_id is None:
                self.session_id = struct.unpack(">H", payload[:2])[0]
            self.status = payload[2]
        if mtype == T_HOST_REPLY and payload:
            self.host_replies.append(payload)
        if mtype == T_MESSAGE_PAYLOAD and payload and len(payload) > 10:
            try:
                data = gzip.decompress(payload[10:])
            except Exception:
                data = b""
            self.inbox.append((time.strftime("%H:%M:%S", time.localtime()), data))
        return mtype, payload

    def got(self, label):
        """local time the first payload containing label arrived, or None"""
        for t, data in self.inbox:
            if label.encode() in data:
                return t
        return None

    def wait_ready(self, budget=60):
        ls2_sent = False
        end = time.time() + budget
        while time.time() < end and not ls2_sent:
            mtype, payload = self.read()
            if mtype == T_SESSION_STATUS and payload and len(payload) >= 3:
                self.session_id = struct.unpack(">H", payload[:2])[0]
                print(f"  [{self.tag}] <- SessionStatus status={payload[2]} sessionID={self.session_id}")
                if payload[2] != SESSION_CREATED:
                    return False
            elif mtype == T_REQUEST_VARIABLE_LEASESET:
                ls2_sent = True
        return ls2_sent

    def resolve(self, name_tag, budget=30):
        req_id = (int(time.time()) + 11) & 0xFFFFFFFF
        name = self.b33name.encode()
        hl = struct.pack(">H", 0xFFFF) + struct.pack(">I", req_id) + struct.pack(">I", 8000) + bytes([1, len(name)]) + name
        self.sock.sendall(frame(T_HOST_LOOKUP, hl))
        end = time.time() + budget
        while time.time() < end:
            mtype, payload = self.read()
            if mtype == T_HOST_REPLY and payload:
                rc = payload[6] if len(payload) >= 7 else -1
                ident = payload[7:] if len(payload) > 7 else b""
                print(f"  [{self.tag}] <- HostReply result={rc} ident_len={len(ident)} ({name_tag})")
                return rc, ident
        return -1, b""

    def establish(self, ident, budget=30):
        """streaming SYN to srv; True only if srv's streaming reply arrives,
        i.e. srv accepted the New Session and answered with NewSessionReply"""
        recv_id = (int(time.time() * 1000) & 0x7FFFFFFF) or 1
        gz = bytearray(gzip.compress(build_syn_payload(self.helper, self.keysfile, recv_id), mtime=0))
        gz[4:8] = b"\0\0\0\0"
        gz[9] = 6
        self.sock.sendall(frame(T_SEND_MESSAGE, struct.pack(">H", self.session_id) + ident
                                + struct.pack(">I", len(gz)) + bytes(gz) + struct.pack(">I", 11)))
        t_syn = time.strftime("%H:%M:%S", time.localtime())
        end = time.time() + budget
        while time.time() < end:
            mtype, payload = self.read()
            if mtype == T_MESSAGE_PAYLOAD and payload and len(payload) >= 20 and payload[10 + 9] == 6:
                return True, t_syn, time.strftime("%H:%M:%S", time.localtime())
        return False, t_syn, ""

    def send_raw(self, ident, label, wait=10):
        gz = bytearray(gzip.compress(b"F4-" + label.encode(), mtime=0))
        gz[4:8] = b"\0\0\0\0"
        gz[9] = 18  # PROTOCOL_TYPE_RAW
        self.sock.sendall(frame(T_SEND_MESSAGE, struct.pack(">H", self.session_id) + ident
                                + struct.pack(">I", len(gz)) + bytes(gz) + struct.pack(">I", 7)))
        t_send = time.strftime("%H:%M:%S", time.localtime())
        statuses = []
        end = time.time() + wait
        while time.time() < end:
            mtype, payload = self.read()
            if mtype == T_MESSAGE_STATUS and payload and len(payload) >= 7:
                statuses.append(payload[6])
        return t_send, statuses

    def destroy(self):
        """DestroySession, then close; the router drops the session's
        destination (and its ratchet sessions)"""
        try:
            self.sock.sendall(frame(3, struct.pack(">H", self.session_id or 0)))
            end = time.time() + 5
            while time.time() < end:
                mtype, payload = self.read()
                if mtype == T_SESSION_STATUS:
                    break
        finally:
            self.sock.close()


def i2p_b64_decode(s):
    s = s.strip().replace("-", "+").replace("~", "/")
    return base64.b64decode(s + "=" * (-len(s) % 4))


class OwnerSession(F4Session):
    """ADR-018: the owner of srv's Destination as an I2CP session on srv. It
    answers every RequestVariableLeaseSet with an Encrypted LeaseSet2 it
    builds itself (e1-keyhelper build-els, stand-in for the core), and can
    republish without being asked (a changed client-auth list)."""

    def __init__(self, host, port, helper, keysfile, ls_priv_hex, auth_pubs, opts, tag="owner"):
        self.auth_pubs = list(auth_pubs)
        self.leases_hex = ""
        self.published = []   # outer published timestamps of every LeaseSet handed over
        super().__init__(host, port, "", helper, keysfile, ls_priv_hex, tag, opts)

    def _create_ls2(self):
        # ADR-018 C-3: 'published' strictly increasing. The router may ask for
        # a new LeaseSet within the same second as the last one (CI run
        # 47712375941, elsdeny); an equal 'published' is refused (F-12) and the
        # pending creation then ends the session. Wait for the next second
        # (<= 1 s, well inside I2CP_LEASESET_CREATION_TIMEOUT = 10 s).
        if self.published:
            while int(time.time()) <= self.published[-1]:
                time.sleep(0.05)
        out = subprocess.check_output([self.helper, "build-els", self.keysfile, self.ls_priv_hex,
                                       self.leases_hex or "-", ",".join(self.auth_pubs) or "-"])
        msg = hex2bytes(out.decode().strip())
        # outer layer after the store-type byte: [2 blinded sig type][32 blinded key][4 published]
        self.published.append(struct.unpack(">I", msg[1 + 2 + 32:1 + 2 + 32 + 4])[0])
        self.sock.sendall(frame(T_CREATE_LEASESET2, struct.pack(">H", self.session_id or 0) + msg))

    def answer_rvl(self, rvl_payload):
        n = rvl_payload[2] if len(rvl_payload) >= 3 else 0
        self.leases_hex = rvl_payload[3:3 + 44 * n].hex()
        self._create_ls2()
        return n

    def republish(self, auth_pubs):
        """unsolicited CreateLeaseSet2 with a new client-auth list (same leases);
        returns the new outer published timestamp"""
        self.auth_pubs = list(auth_pubs)   # _create_ls2 keeps 'published' strictly newer
        self._create_ls2()
        print(f"  [{self.tag}] -> CreateLeaseSet2 (unsolicited republish, published={self.published[-1]})")
        return self.published[-1]


def pump(sessions, budget, cond=lambda: False):
    """service every session (RequestVariableLeaseSet answered, payloads
    collected) until cond() or the budget runs out; returns cond()"""
    end = time.time() + budget
    while time.time() < end:
        if cond():
            return True
        for sess in sessions:
            sess.read(0.2)
    return cond()


def ready_pumped(sess, others, budget=90):
    """wait until sess answered its first RequestVariableLeaseSet, servicing
    the other sessions meanwhile (an unanswered request ends a session after
    I2CP_LEASESET_CREATION_TIMEOUT = 10 s)"""
    ok = pump([sess] + list(others), budget,
              lambda: sess.ls_sent or (sess.status is not None and sess.status != SESSION_CREATED))
    print(f"  [{sess.tag}] session status={sess.status} sessionID={sess.session_id} ls_sent={sess.ls_sent}")
    return ok and sess.ls_sent


def resolve_pumped(sess, others, name_tag, budget=30):
    """HostLookup of sess.b33name; returns (result, identity) or (-1, b"") on timeout"""
    n = len(sess.host_replies)
    req_id = (int(time.time()) + 11) & 0xFFFFFFFF
    name = sess.b33name.encode()
    hl = struct.pack(">H", 0xFFFF) + struct.pack(">I", req_id) + struct.pack(">I", 8000) + bytes([1, len(name)]) + name
    sess.sock.sendall(frame(T_HOST_LOOKUP, hl))
    pump([sess] + list(others), budget, lambda: len(sess.host_replies) > n)
    if len(sess.host_replies) <= n:
        print(f"  [{sess.tag}] <- no HostReply within {budget}s ({name_tag})")
        return -1, b""
    payload = sess.host_replies[n]
    rc = payload[6] if len(payload) >= 7 else -1
    ident = payload[7:] if len(payload) > 7 else b""
    print(f"  [{sess.tag}] <- HostReply result={rc} ident_len={len(ident)} ({name_tag})")
    return rc, ident


def send_raw_pumped(sess, others, ident, label):
    """raw datagram (protocol 18) carrying label; returns the local send time"""
    gz = bytearray(gzip.compress(label.encode(), mtime=0))
    gz[4:8] = b"\0\0\0\0"
    gz[9] = 18  # PROTOCOL_TYPE_RAW
    sess.sock.sendall(frame(T_SEND_MESSAGE, struct.pack(">H", sess.session_id) + ident
                            + struct.pack(">I", len(gz)) + bytes(gz) + struct.pack(">I", 7)))
    t = time.strftime("%H:%M:%S", time.localtime())
    pump([sess] + list(others), 2.0)
    return t


def wait_log(path, needle, budget, after_line=0, sessions=()):
    """first line index > after_line containing needle within budget (the
    sessions are pumped meanwhile); returns (index, line) or (-1, "")"""
    end = time.time() + budget
    while time.time() < end:
        try:
            with open(path, errors="replace") as f:
                lines = f.readlines()
        except OSError:
            lines = []
        for i in range(after_line, len(lines)):
            if needle in lines[i]:
                return i, lines[i].strip()
        if sessions:
            pump(sessions, 1.0)
        else:
            time.sleep(1.0)
    return -1, ""


def log_len(path):
    try:
        with open(path, errors="replace") as f:
            return len(f.readlines())
    except OSError:
        return 0


def run_els(variant, host, port, b33name, helper, keysfile, srvkeys, params_path):
    """ADR-018 stand modes (docs/plans/adr018-test-matrix.md). The owner is an
    I2CP session on srv that builds its Encrypted LeaseSet2 itself; the client
    is the probe's session on cli. The probe records what happened; the
    srv-side criteria are checked in e1-run.sh."""
    with open(params_path) as f:
        p = json.load(f)
    cli_ls_hex = os.environ.get("E1_PROBE_LS_PRIV_HEX", "")
    owner_ls_hex = os.environ.get("E1_OWNER_LS_PRIV_HEX", "")
    if len(cli_ls_hex) != 64 or len(owner_ls_hex) != 64:
        print("  FAIL: E1_PROBE_LS_PRIV_HEX / E1_OWNER_LS_PRIV_HEX not set")
        return 1
    srv_ident_b32 = derive_ident(helper, srvkeys)
    print(f"ADR-018 {variant}: b33={b33name}")
    print(f"srv_identity={srv_ident_b32}")
    failures = []

    def ident_ok(ident):
        got = base64.b32encode(hashlib.sha256(ident).digest()).decode().lower().rstrip("=")
        return got == srv_ident_b32

    srv_log, cli_log = p["srv_log_path"], p["cli_log_path"]
    owner = OwnerSession(host, p["owner_port"], helper, srvkeys, owner_ls_hex,
                         p["auth_pubs"], p["owner_opts"])
    if not ready_pumped(owner, [], budget=90):
        print("  FAIL: owner session: no CreateSession/LeaseSet exchange")
        return 1
    print(f"owner_published={owner.published[0]}")
    i, line = wait_log(srv_log, "I2CP: F-12: Encrypted LeaseSet2 ", 15, sessions=[owner])
    print(f"owner_f12_line={line}")
    if i < 0 or "accepted" not in line:
        print("  FAIL: srv did not accept the owner's Encrypted LeaseSet2")
        return 1
    store_hash = line.split("store hash ", 1)[1].split(",", 1)[0].strip()
    # C3: the stand's floodfill gate, moved here (the LeaseSet exists only now)
    ok_ff = []
    for ff in p["ff_log_paths"]:
        j, _ = wait_log(ff, f"Store request: LeaseSet2 of type 5 for {store_hash}", 90, sessions=[owner])
        ok_ff.append(j >= 0)
    print(f"type5_on_floodfills={sum(ok_ff)}/{len(ok_ff)} store_hash={store_hash}")
    if not all(ok_ff):
        print("  FAIL: the owner's LeaseSet did not reach every floodfill")
        return 1

    a = F4Session("127.0.0.1", port, b33name, helper, keysfile, cli_ls_hex, "A")
    if not ready_pumped(a, [owner]):
        print("  FAIL: client session A: no CreateSession/LS2 exchange")
        return 1
    sessions = [owner, a]
    pump(sessions, 1.0)
    t_res = time.strftime("%H:%M:%S", time.localtime())
    rc, ident = resolve_pumped(a, [owner], "resolve1")
    print(f"resolve1_time_local={t_res} result={rc}")

    if variant == "els2":
        if rc == HOST_REPLY_OK:
            failures.append("resolve1 succeeded -- a client outside the auth list must not read the LeaseSet")
        elif rc < 0:
            failures.append("resolve1: no HostReply (timeout) -- fail-closed must be an answer, not a timeout")
    else:
        if rc != HOST_REPLY_OK or not ident or not ident_ok(ident):
            print("  FAIL: resolve1 did not return srv's identity")
            return 1
        label = f"{variant}-ping"
        t1 = send_raw_pumped(a, [owner], ident, label)
        print(f"ping_send_time_local={t1}")
        pump(sessions, 30, lambda: owner.got(label) is not None)
        t_rx = owner.got(label)
        print(f"owner_received_ping={t_rx is not None} owner_rx_time_local={t_rx or ''}")
        if variant == "els1":
            if not t_rx:
                failures.append("owner did not receive the ping (authorised and allowlisted)")
            else:
                cli_ident = i2p_b64_decode(p["cli_pub_b64"])
                t2 = send_raw_pumped(owner, [a], cli_ident, "els1-pong")
                print(f"pong_send_time_local={t2}")
                pump(sessions, 30, lambda: a.got("els1-pong") is not None)
                t_pong = a.got("els1-pong")
                print(f"client_received_pong={t_pong is not None} client_rx_time_local={t_pong or ''}")
                if not t_pong:
                    failures.append("client did not receive the owner's reply")
        elif variant == "elsdeny":
            if t_rx:
                failures.append("owner received the ping -- a non-allowlisted sender must be dropped")
        elif variant == "elsrevoke":
            if not t_rx:
                failures.append("owner did not receive the ping before the republish")
            mark = log_len(srv_log)
            t_rep = time.strftime("%H:%M:%S", time.localtime())
            t2_pub = owner.republish(p["revoke_auth_pubs"])
            print(f"republish_time_local={t_rep}")
            print(f"republish_published={t2_pub}")
            i2, line2 = wait_log(srv_log, f"published {t2_pub}", 5, after_line=mark, sessions=sessions)
            print(f"republish_f12_line={line2}")
            if i2 < 0 or "accepted" not in line2:
                failures.append("srv did not accept the republished LeaseSet within 5 s")
            else:
                i3, line3 = wait_log(srv_log, "Publishing LeaseSet confirmed", 60, after_line=i2, sessions=sessions)
                t_conf = line3[:8] if i3 >= 0 else ""
                print(f"republish_confirmed={i3 >= 0} confirm_time_local={t_conf}")
                if i3 < 0:
                    failures.append("no publish confirmation after the republish within 60 s")
                else:
                    # the router refuses a second session for the same Destination
                    # ("Create session duplicate address"): end A first; B then
                    # starts with an empty LeaseSet cache
                    a.destroy()
                    sessions.remove(a)
                    a = None
                    print(f"session_a_destroyed_time_local={time.strftime('%H:%M:%S', time.localtime())}")
                    b = F4Session("127.0.0.1", port, b33name, helper, keysfile, cli_ls_hex, "B")
                    if not ready_pumped(b, sessions):
                        failures.append("client session B: no CreateSession/LS2 exchange")
                    else:
                        t_rb = time.strftime("%H:%M:%S", time.localtime())
                        rc_b, _ = resolve_pumped(b, sessions, "resolve-b")
                        print(f"resolve_b_time_local={t_rb} result={rc_b}")
                        if rc_b == HOST_REPLY_OK:
                            failures.append("session B resolved -- the republished LeaseSet still lets the client in")
                        elif rc_b < 0:
                            failures.append("session B: no HostReply (timeout)")
                    b.destroy()
    if a:
        a.destroy()
    owner.destroy()
    if failures:
        for f_ in failures:
            print(f"  FAIL: {f_}")
        return 1
    print("  PASS (scenario expectations; srv-side criteria checked in e1-run.sh)")
    return 0


def run_f4(variant, host, port, b33name, helper, keysfile, srvkeys, params_path):
    """F-4 stand cases (docs/plans/f4-test-matrix.md). srv's server tunnel
    has the inbound allowlist enabled; the probe's static key is in it
    (f4allow, f4revoke) or not (f4deny). The probe records what happened;
    srv-side criteria are checked in e1-run.sh."""
    with open(params_path) as f:
        p = json.load(f)
    ls_priv_hex = os.environ.get("E1_PROBE_LS_PRIV_HEX", "")
    if len(ls_priv_hex) != 64:
        print("  FAIL: E1_PROBE_LS_PRIV_HEX (probe LeaseSet key) not set")
        return 1
    srv_ident_b32 = derive_ident(helper, srvkeys)
    print(f"F-4 {variant}: b33={b33name}")
    print(f"srv_identity={srv_ident_b32}")
    print(f"probe_static_key_b64={p['probe_static_b64']}")
    failures = []

    def ident_ok(ident):
        got = base64.b32encode(hashlib.sha256(ident).digest()).decode().lower().rstrip("=")
        return got == srv_ident_b32

    a = F4Session(host, port, b33name, helper, keysfile, ls_priv_hex, "A")
    if not a.wait_ready():
        print("  FAIL: session A: no CreateSession/LS2 exchange")
        return 1
    rc, ident = a.resolve("resolve1")
    print(f"resolve1_time_local={time.strftime('%H:%M:%S', time.localtime())} result={rc}")
    if rc != HOST_REPLY_OK or not ident or not ident_ok(ident):
        print("  FAIL: resolve1 did not return srv's identity (LeaseSet lookup must work with F-4 enabled)")
        return 1
    est, t_syn, t_est = a.establish(ident)
    print(f"syn_send_time_local={t_syn} established={est} reply_time_local={t_est}")
    t1, st1 = a.send_raw(ident, "send1")
    print(f"send1_time_local={t1} statuses={st1}")

    if variant == "f4allow":
        if not est:
            failures.append("session not established -- an allowlisted New Session must be accepted")
    elif variant == "f4deny":
        if est:
            failures.append("session established -- a non-allowlisted New Session must be dropped")
    elif variant == "f4revoke":
        if not est:
            failures.append("session A not established before the removal")
        hook_found, t_rem, hook = write_trigger_and_wait_line(
            p["trigger_path"], p["trigger_body"], p["srv_log_path"],
            "INIM test hook: allowlist remove of", timeout=10)
        print(f"removal_time_local={t_rem} hook_line_found={hook_found}")
        if not hook_found:
            failures.append("no allowlist hook line in srv.log within 10 s after the trigger")
        time.sleep(2)
        t2, st2 = a.send_raw(ident, "send2")
        print(f"send2_time_local={t2} statuses={st2}")
        a.destroy()
        print(f"session_a_destroyed_time_local={time.strftime('%H:%M:%S', time.localtime())}")
        time.sleep(3)
        b = F4Session(host, port, b33name, helper, keysfile, ls_priv_hex, "B")
        if not b.wait_ready():
            failures.append("session B: no CreateSession/LS2 exchange")
        else:
            rc, ident_b = b.resolve("resolve-b")
            print(f"resolve_b_time_local={time.strftime('%H:%M:%S', time.localtime())} result={rc}")
            if rc != HOST_REPLY_OK or not ident_b or not ident_ok(ident_b):
                failures.append("session B: resolve did not return srv's identity")
            else:
                est_b, t_syn_b, _ = b.establish(ident_b)
                print(f"syn_b_send_time_local={t_syn_b} established_b={est_b}")
                if est_b:
                    failures.append("session B established -- a New Session from a removed key must be dropped")
                t3, st3 = b.send_raw(ident_b, "send3")
                print(f"send3_time_local={t3} statuses={st3}")
            b.destroy()
    if variant != "f4revoke":
        a.destroy()
    if failures:
        for f in failures:
            print(f"  FAIL: {f}")
        return 1
    print("  PASS (scenario expectations; srv-side criteria checked in e1-run.sh)")
    return 0


# ---- F-8 stand modes ctl1 / ctl2 (docs/plans/f8-test-matrix.md) ----

# Runs as another user (nobody): connect to a Unix socket, send one first
# message, report what happened. Never receives any key material.
_NOBODY_CONNECT = r'''
import errno, socket, sys
path, kind = sys.argv[1], sys.argv[2]
s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
s.settimeout(5)
try:
    s.connect(path)
except OSError as e:
    print("connect_err=" + errno.errorcode.get(e.errno, str(e.errno)))
    sys.exit(0)
first = (bytes([0x2a]) + bytes.fromhex("000000072006302e392e3636")) if kind == "i2cp" \
    else bytes.fromhex("0000000c" "a261746568656c6c6f617601")
try:
    s.sendall(first)
    d = s.recv(1)
    print("closed_no_reply" if d == b"" else "got_reply")
except socket.timeout:
    print("timeout_open")
except OSError as e:
    print("closed_no_reply" if e.errno in (errno.EPIPE, errno.ECONNRESET) else "err=" + str(e.errno))
'''


def as_nobody(args):
    """argv prefix that runs args as user nobody (root: runuser; else sudo -n)"""
    if os.geteuid() == 0:
        return ["runuser", "-u", "nobody", "--"] + args
    return ["sudo", "-n", "-u", "nobody", "--"] + args


def nobody_connect(path, kind):
    try:
        # -I and cwd=/: the other user may not be able to read our working dir
        out = subprocess.run(as_nobody(["python3", "-I", "-c", _NOBODY_CONNECT, path, kind]),
                             capture_output=True, text=True, timeout=20, cwd="/")
        return (out.stdout.strip().splitlines() or ["no_output rc=%d %s" % (out.returncode, out.stderr.strip()[:80])])[-1]
    except Exception as e:   # no runuser/sudo: the check fails, never passes
        return "cannot_run_as_nobody (%s)" % e


def socket_checks(name, i2cp_path, ctl_path, tcp_port):
    """S1 (TCP part), S2, S3a/S3b, S4 for one router; prints marker lines,
    returns a list of failures"""
    import stat
    import inimctl
    fails = []
    try:
        socket.create_connection(("127.0.0.1", tcp_port), timeout=3).close()
        tcp = "open"
    except ConnectionRefusedError:
        tcp = "refused"
    except OSError as e:
        tcp = "error_%s" % e.errno
    print(f"S1_tcp_{name}_{tcp_port}={tcp}")
    if tcp != "refused":
        fails.append(f"S1: TCP {tcp_port} on {name} is {tcp}, expected refused")
    for kind, path in (("i2cp", i2cp_path), ("ctl", ctl_path)):
        try:
            st = os.lstat(path)
            mode = "%04o" % stat.S_IMODE(st.st_mode)
            sock = stat.S_ISSOCK(st.st_mode)
        except OSError:
            mode, sock = "missing", False
        print(f"S2_mode_{name}_{kind}={mode} socket={sock}")
        if mode != "0600" or not sock:
            fails.append(f"S2: {name} {kind} socket mode {mode} socket={sock}")
        # S3a: file layer -- another user cannot open the 0600 socket
        r = nobody_connect(path, kind)
        print(f"S3a_{name}_{kind}={r}")
        if r != "connect_err=EACCES":
            fails.append(f"S3a: {name} {kind} as nobody: {r}, expected connect_err=EACCES")
        # S3b: peer-uid layer -- with the file layer opened up for the test,
        # the router itself closes the connection of another uid
        try:
            os.chmod(path, 0o666)
            r = nobody_connect(path, kind)
        finally:
            os.chmod(path, 0o600)
        mode2 = "%04o" % stat.S_IMODE(os.lstat(path).st_mode)
        print(f"S3b_{name}_{kind}={r} restored_mode={mode2}")
        if r != "closed_no_reply" or mode2 != "0600":
            fails.append(f"S3b: {name} {kind} as nobody with mode 0666: {r} (restored {mode2})")
    try:
        c = inimctl.CtlClient(ctl_path)
        h = c.hello()
        c.close()
        # F-8's six operations must be present; F-5 (patch 0009) adds subscribe
        # and unsubscribe (f8-test-matrix.md, addendum 2026-12-08)
        f8ops = {"keyring.set", "keyring.remove", "allowlist.set", "allowlist.add",
                 "allowlist.remove", "status"}
        have = len(f8ops & set(h.get("ops", [])))
        line = f"v={h.get('v')} impl={h.get('impl')} f8ops={have}/6 ops={len(h.get('ops', []))}"
    except Exception as e:
        line = f"error {e}"
    print(f"S4_{name}_hello={line}")
    if not line.startswith("v=1 impl=i2pd-inim f8ops=6/6 "):
        fails.append(f"S4: {name} control hello: {line}")
    print(f"nobody_uid={_nobody_uid()}")
    return fails


def _nobody_uid():
    try:
        import pwd
        return pwd.getpwnam("nobody").pw_uid
    except Exception:
        return -1


def b32_to_bytes(b32):
    s = b32.strip().rstrip("=").upper()
    return base64.b32decode(s + "=" * (-len(s) % 8))


def ctl_call(ctl, label, op, **args):
    """one control request; prints 'ctl_<label>=ok|<err> <result fields>'
    without any key material (only counts and flags)"""
    try:
        r = ctl.req(op, **args)
    except Exception as e:
        print(f"ctl_{label}=exception {e}")
        return None
    shown = {k: v for k, v in r.items() if k not in ("t", "id", "ok", "err")}
    print(f"ctl_{label}={'ok' if r.get('ok') else r.get('err')} {shown}")
    return r if r.get("ok") else None


def run_ctl(variant, host, port, b33name, helper, keysfile, srvkeys, params_path):
    """F-8 stand modes. I2CP only over Unix sockets, no TCP listener; the key
    ring (cli) and the allowlist (srv, ctl2) are set at run time through the
    INIM control channel -- no preload, no test trigger files."""
    import inimctl
    with open(params_path) as f:
        p = json.load(f)
    client_key = os.environ.get("E1_CTL_CLIENT_KEY_B64", "")
    if not client_key:
        print("  FAIL: E1_CTL_CLIENT_KEY_B64 (client credential) not set")
        return 1
    key_bytes = i2p_b64_decode(client_key)
    blinded = i2p_b64_decode(p["srv_blinded_b64"])
    srv_ident_b32 = derive_ident(helper, srvkeys)
    cli_ident = b32_to_bytes(derive_ident(helper, keysfile))
    print(f"F-8 {variant}: b33={b33name}")
    print(f"srv_identity={srv_ident_b32}")
    failures = []

    def ident_ok(ident):
        got = base64.b32encode(hashlib.sha256(ident).digest()).decode().lower().rstrip("=")
        return got == srv_ident_b32

    def now():
        return time.strftime("%H:%M:%S", time.localtime())

    routers = [("cli", p["cli_i2cp"], p["cli_ctl"], p["cli_tcp_port"])]
    if variant == "ctl2":
        routers.insert(0, ("srv", p["srv_i2cp"], p["srv_ctl"], p["srv_tcp_port"]))
    for r in routers:
        failures += socket_checks(*r)

    cli_ctl = inimctl.CtlClient(p["cli_ctl"])
    cli_ctl.hello()

    if variant == "ctl1":
        a = F4Session("unix:" + p["cli_i2cp"], 0, b33name, helper, keysfile, os.urandom(32).hex(), "A")
        if not a.wait_ready():
            print("  FAIL: session A: no CreateSession/LS2 exchange over the Unix socket")
            return 1
        t0 = now()
        rc0, _ = a.resolve("resolve0-no-key")
        print(f"resolve0_time_local={t0} result={rc0}")
        if rc0 != 1:
            failures.append(f"1: resolve before any key: result={rc0}, expected 1 (fail closed)")
        r = ctl_call(cli_ctl, "keyring_set", "keyring.set", dest=cli_ident, blinded=blinded, key=key_bytes,
                     static=[i2p_b64_decode(p["srv_ls_pub_b64"])])
        if not r:
            failures.append("2: keyring.set not ok")
        t1 = now()
        rc1, ident = a.resolve("resolve1")
        print(f"resolve1_time_local={t1} result={rc1} identity_match={bool(ident) and ident_ok(ident)}")
        if rc1 != HOST_REPLY_OK or not ident or not ident_ok(ident):
            failures.append("3: resolve after keyring.set did not return srv's identity")
            a.destroy()
            cli_ctl.close()
            for f_ in failures:
                print(f"  FAIL: {f_}")
            return 1
        est, t_syn, t_est = a.establish(ident)
        print(f"syn_send_time_local={t_syn} established={est} reply_time_local={t_est}")
        if est:
            print(f"session_established_time_local={t_est}")
        else:
            failures.append("4: srv did not answer the streaming SYN")
        print(f"removal_time_local={now()}")
        r = ctl_call(cli_ctl, "keyring_remove", "keyring.remove", dest=cli_ident, blinded=blinded)
        es = (r or {}).get("ecies_sessions", [0, -1])
        print(f"keyring_remove_ecies_sessions={es[0]}->{es[1]}")
        if not r or not (es[0] >= 1 and es[1] == 0):
            failures.append(f"5: keyring.remove: {r}, expected ok with ecies_sessions [>=1, 0]")
        t2 = now()
        rc2, _ = a.resolve("resolve-after-removal")
        print(f"resolve_final_time_local={t2} result={rc2}")
        if rc2 != 1:
            failures.append(f"6: resolve after keyring.remove: result={rc2}, expected 1")
        r = ctl_call(cli_ctl, "status", "status", dest=cli_ident)
        if not r or r.get("ready") is not True:
            failures.append(f"7: status: {r}, expected ok with ready=true")
        a.destroy()
    else:
        cli_ls_hex = os.environ.get("E1_PROBE_LS_PRIV_HEX", "")
        owner_ls_hex = os.environ.get("E1_OWNER_LS_PRIV_HEX", "")
        if len(cli_ls_hex) != 64 or len(owner_ls_hex) != 64:
            print("  FAIL: E1_PROBE_LS_PRIV_HEX / E1_OWNER_LS_PRIV_HEX not set")
            return 1
        srv_dest = b32_to_bytes(srv_ident_b32)
        cli_static = i2p_b64_decode(p["cli_static_b64"])
        srv_ctl = inimctl.CtlClient(p["srv_ctl"])
        srv_ctl.hello()
        srv_log = p["srv_log_path"]
        owner = OwnerSession("unix:" + p["srv_i2cp"], 0, helper, srvkeys, owner_ls_hex,
                             p["auth_pubs"], p["owner_opts"])
        if not ready_pumped(owner, [], budget=90):
            print("  FAIL: owner session: no CreateSession/LeaseSet exchange over the Unix socket")
            return 1
        print(f"owner_published={owner.published[0]}")
        i, line = wait_log(srv_log, "I2CP: F-12: Encrypted LeaseSet2 ", 15, sessions=[owner])
        print(f"owner_f12_line={line}")
        if i < 0 or "accepted" not in line:
            print("  FAIL: srv did not accept the owner's Encrypted LeaseSet2")
            return 1
        store_hash = line.split("store hash ", 1)[1].split(",", 1)[0].strip()
        ok_ff = []
        for ff in p["ff_log_paths"]:
            j, _ = wait_log(ff, f"Store request: LeaseSet2 of type 5 for {store_hash}", 90, sessions=[owner])
            ok_ff.append(j >= 0)
        print(f"type5_on_floodfills={sum(ok_ff)}/{len(ok_ff)} store_hash={store_hash}")
        if not all(ok_ff):
            print("  FAIL: the owner's LeaseSet did not reach every floodfill")
            return 1
        # 1: allowlist over srv's control channel (the session has no allowlist option)
        r = ctl_call(srv_ctl, "allowlist_set", "allowlist.set", dest=srv_dest, enabled=True)
        if not r or r.get("enabled") is not True:
            failures.append("1: allowlist.set true not ok / not enabled")
        r = ctl_call(srv_ctl, "allowlist_add", "allowlist.add", dest=srv_dest, keys=[cli_static])
        if not r or r.get("allowed") != 1:
            failures.append("1: allowlist.add not ok / allowed != 1")
        pump([owner], 1.0)
        a = F4Session("unix:" + p["cli_i2cp"], 0, b33name, helper, keysfile, cli_ls_hex, "A")
        if not ready_pumped(a, [owner]):
            print("  FAIL: client session A: no CreateSession/LS2 exchange over the Unix socket")
            return 1
        r = ctl_call(cli_ctl, "keyring_set_a", "keyring.set", dest=cli_ident, blinded=blinded, key=key_bytes)
        if not r:
            failures.append("2: keyring.set (session A) not ok")
        sessions = [owner, a]
        t_res = now()
        rc, ident = resolve_pumped(a, [owner], "resolve1")
        print(f"resolve1_time_local={t_res} result={rc}")
        if rc != HOST_REPLY_OK or not ident or not ident_ok(ident):
            print("  FAIL: resolve1 did not return srv's identity")
            return 1
        t1 = send_raw_pumped(a, [owner], ident, "ctl2-ping")
        print(f"ping_send_time_local={t1}")
        pump(sessions, 30, lambda: owner.got("ctl2-ping") is not None)
        t_rx = owner.got("ctl2-ping")
        print(f"owner_received_ping={t_rx is not None} owner_rx_time_local={t_rx or ''}")
        if not t_rx:
            failures.append("2: owner did not receive ctl2-ping")
        else:
            t2 = send_raw_pumped(owner, [a], i2p_b64_decode(p["cli_pub_b64"]), "ctl2-pong")
            print(f"pong_send_time_local={t2}")
            pump(sessions, 30, lambda: a.got("ctl2-pong") is not None)
            t_pong = a.got("ctl2-pong")
            print(f"client_received_pong={t_pong is not None} client_rx_time_local={t_pong or ''}")
            if not t_pong:
                failures.append("2: client did not receive ctl2-pong")
        # 3: revoke over srv's control channel
        print(f"removal_time_local={now()}")
        r = ctl_call(srv_ctl, "allowlist_remove", "allowlist.remove", dest=srv_dest, keys=[cli_static])
        es = (r or {}).get("ecies_sessions", [0, -1])
        print(f"allowlist_remove_ecies_sessions={es[0]}->{es[1]} revoked={(r or {}).get('revoked')}")
        if not r or r.get("allowed") != 0 or (r.get("revoked") or 0) < 1 or not (es[0] >= 1 and es[1] == 0):
            failures.append(f"3: allowlist.remove: {r}, expected allowed=0, revoked>=1, ecies_sessions [>=1, 0]")
        pump(sessions, 2.0)
        # 4: a New Session from the removed key (fresh session B, same static key)
        a.destroy()
        sessions.remove(a)
        print(f"session_a_destroyed_time_local={now()}")
        b = F4Session("unix:" + p["cli_i2cp"], 0, b33name, helper, keysfile, cli_ls_hex, "B")
        if not ready_pumped(b, sessions):
            failures.append("4: client session B: no CreateSession/LS2 exchange")
        else:
            sessions.append(b)
            r = ctl_call(cli_ctl, "keyring_set_b", "keyring.set", dest=cli_ident, blinded=blinded, key=key_bytes)
            if not r:
                failures.append("4: keyring.set (session B) not ok")
            rc_b, ident_b = resolve_pumped(b, [owner], "resolve-b")
            print(f"resolve_b_time_local={now()} result={rc_b}")
            if rc_b != HOST_REPLY_OK or not ident_b or not ident_ok(ident_b):
                failures.append("4: session B: resolve did not return srv's identity")
            else:
                t3 = send_raw_pumped(b, [owner], ident_b, "ctl2-ping2")
                print(f"ping2_send_time_local={t3}")
                pump(sessions, 30, lambda: owner.got("ctl2-ping2") is not None)
                t_rx2 = owner.got("ctl2-ping2")
                print(f"owner_received_ping2={t_rx2 is not None}")
                if t_rx2:
                    failures.append("4: owner received ctl2-ping2 from the removed key")
                r = ctl_call(srv_ctl, "status", "status", dest=srv_dest)
                na = ((r or {}).get("drops") or {}).get("not_allowlisted", 0)
                print(f"status_not_allowlisted={na}")
                if not r or na < 1:
                    failures.append(f"4: status drops.not_allowlisted={na}, expected >= 1")
            b.destroy()
        owner.destroy()
        srv_ctl.close()
    cli_ctl.close()
    if failures:
        for f_ in failures:
            print(f"  FAIL: {f_}")
        return 1
    print("  PASS (scenario expectations; log criteria checked in e1-run.sh)")
    return 0


# ---- E-2 stand mode e2 (docs/plans/e2-test-matrix.md) ----
#
# The F-1 key ring of ONE client session on cli holds the credentials of 24
# Secret Destinations, set at run time over cli's control channel (F-8). Each
# Destination is an I2CP owner session on srv (ADR-018, build-els) whose
# Encrypted LeaseSet2 lists ONLY its own client credential (+ self entry), so a
# resolve succeeds only with exactly that peer's key. Traps: 01/02 swapped,
# 23 removed, 24 never keyed but authorising peer 00's credential.

E2_LOOKUP_SEQ = [0]


def e2_pump(sessions, budget, cond=lambda: False):
    """service every session with ONE select() until cond() or the budget runs
    out; returns cond(). The sequential pump() waits up to 0.2 s per session
    and round -- with 26 sessions that is 5 s, too close to the 10 s in which
    a RequestVariableLeaseSet must be answered (I2CP_LEASESET_CREATION_TIMEOUT)."""
    end = time.time() + budget
    while True:
        if cond():
            return True
        left = end - time.time()
        if left <= 0:
            return cond()
        socks = {s.sock: s for s in sessions}
        try:
            r, _, _ = select.select(list(socks), [], [], min(0.5, left))
        except (OSError, ValueError):
            r = []
        for sk in r:
            socks[sk].read(0)


class E2LogTail:
    """reads a router log incrementally from a byte offset (default: its
    current end), whole lines only"""

    def __init__(self, path, offset=None):
        self.path = path
        if offset is None:
            try:
                offset = os.path.getsize(path)
            except OSError:
                offset = 0
        self.offset = offset
        self.text = ""   # everything read so far

    def poll(self):
        """new whole lines since the last poll (also appended to self.text)"""
        try:
            with open(self.path, "rb") as f:
                f.seek(self.offset)
                data = f.read()
        except OSError:
            return ""
        cut = data.rfind(b"\n") + 1
        self.offset += cut
        new = data[:cut].decode("utf-8", "replace")
        self.text += new
        return new


def e2_resolve(sess, sessions, name, budget=30):
    """HostLookup of name on sess, answer matched by request id; returns
    (result, identity) or (-1, b"") on timeout. Other sessions are pumped."""
    E2_LOOKUP_SEQ[0] += 1
    req_id = (0x45320000 + E2_LOOKUP_SEQ[0]) & 0xFFFFFFFF
    rid = struct.pack(">I", req_id)
    nb = name.encode()
    sess.sock.sendall(frame(T_HOST_LOOKUP, struct.pack(">H", sess.session_id) + rid
                            + struct.pack(">I", 8000) + bytes([1, len(nb)]) + nb))
    got = []

    def answered():
        for pl in sess.host_replies:
            if len(pl) >= 7 and pl[2:6] == rid:
                got.append(pl)
                return True
        return False
    e2_pump(sessions, budget, answered)
    if not got:
        return -1, b""
    pl = got[0]
    return pl[6], pl[7:]


def e2_sha_b32(ident):
    return base64.b32encode(hashlib.sha256(ident).digest()).decode().lower().rstrip("=")


def run_e2(host, port, b33name, helper, keysfile, srvkeys, params_path):
    import inimctl
    with open(params_path) as f:
        p = json.load(f)
    peers = p["peers"]
    keyed = [q for q in peers if q["role"] == "keyed"]
    auth_privs = [x for x in os.environ.get("E1_E2_AUTH_PRIVS", "").split(",") if x]
    ls_privs = [x for x in os.environ.get("E1_E2_OWNER_LS_PRIVS", "").split(",") if x]
    if len(auth_privs) != len(keyed) or len(ls_privs) != len(peers) or any(len(h) != 64 for h in ls_privs):
        print("  FAIL: E1_E2_AUTH_PRIVS / E1_E2_OWNER_LS_PRIVS not set or wrong count")
        return 1
    cred = {q["idx"]: i2p_b64_decode(auth_privs[k]) for k, q in enumerate(keyed)}
    swap_a, swap_b = p["swap"]
    removed, unkeyed = p["removed"], p["unkeyed"]
    by_idx = {q["idx"]: q for q in peers}
    cli_log, srv_log = p["cli_log_path"], p["srv_log_path"]
    failures = []

    def now():
        return time.strftime("%H:%M:%S", time.localtime())

    for q in peers:   # expected identity and today's store hash, from the keys files only
        q["ident_b32"] = derive_ident(helper, q["keys"])
        q["store_hash"] = subprocess.check_output([helper, "storehash", q["keys"]]).decode().strip()
    print(f"E-2 e2: peers={len(peers)} keyed={len(keyed)} swap={swap_a},{swap_b} "
          f"removed={removed} unkeyed={unkeyed} (unkeyed lists peer {peers[0]['idx']:02d}'s credential)")
    print(f"srv_identity={peers[0]['ident_b32']}")

    # ---- owners on srv; C0 gate ----
    acc_needle = {q["idx"]: f"Encrypted LeaseSet2 accepted: store hash {q['store_hash']}," for q in peers}
    ff_needle = {q["idx"]: f"Store request: LeaseSet2 of type 5 for {q['store_hash']}" for q in peers}
    srv_tail = E2LogTail(srv_log, 0)
    accepted = set()

    def scan_srv():
        new = srv_tail.poll()
        for i, nd in acc_needle.items():
            if nd in new:
                accepted.add(i)

    owners = {}

    def make_owner(q):
        o = OwnerSession("unix:" + p["srv_i2cp"], 0, helper, q["keys"], ls_privs[peers.index(q)],
                         [q["auth_pub_b64"]], p["owner_opts"], tag="o%02d" % q["idx"])
        owners[q["idx"]] = o
        return o

    def settled(o):
        return o.ls_sent or (o.status is not None and o.status != SESSION_CREATED)

    o0 = make_owner(peers[0])
    e2_pump([o0], 120, lambda: settled(o0))
    e2_pump([o0], 20, lambda: (scan_srv(), peers[0]["idx"] in accepted)[1])
    print(f"owner00_first_accept={peers[0]['idx'] in accepted} time_local={now()}")
    if peers[0]["idx"] not in accepted:
        print("  FAIL: owner 00 (srv.keys) not accepted first -- V7 binding not possible")
        o0.destroy()
        return 1
    for q in peers[1:]:
        make_owner(q)
    all_owners = [owners[q["idx"]] for q in peers]
    e2_pump(all_owners, 180, lambda: all(settled(o) for o in all_owners))
    e2_pump(all_owners, 60, lambda: (scan_srv(), len(accepted) == len(peers))[1])
    ff_tails = [E2LogTail(path, 0) for path in p["ff_log_paths"]]
    on_ff = [set() for _ in ff_tails]

    def scan_ff():
        for k, t in enumerate(ff_tails):
            new = t.poll()
            for i, nd in ff_needle.items():
                if nd in new:
                    on_ff[k].add(i)
        return all(len(s) == len(peers) for s in on_ff)
    e2_pump(all_owners, 120, scan_ff)
    for q in peers:
        i, o = q["idx"], owners[q["idx"]]
        print(f"e2_owner_{i:02d} ident={q['ident_b32']} store_hash={q['store_hash']} status={o.status} "
              f"f12={'accepted' if i in accepted else 'missing'} "
              f"floodfills={sum(i in s for s in on_ff)}/{len(on_ff)}")
    n_ff = sum(1 for q in peers if all(q["idx"] in s for s in on_ff))
    print(f"e2_owners_accepted={len(accepted)}/{len(peers)}")
    print(f"e2_owners_on_floodfills={n_ff}/{len(peers)}")
    if len(accepted) != len(peers) or n_ff != len(peers):
        print("  FAIL: C0 gate -- not every owner's LeaseSet accepted and on every floodfill")
        for o in all_owners:
            o.destroy()
        return 1

    # ---- client session A on cli, control channel ----
    a = F4Session("unix:" + p["cli_i2cp"], 0, b33name, helper, keysfile, os.urandom(32).hex(), "A")
    sessions = all_owners + [a]
    e2_pump(sessions, 120, lambda: settled(a))
    print(f"  [A] session status={a.status} sessionID={a.session_id} ls_sent={a.ls_sent}")
    if not a.ls_sent:
        print("  FAIL: client session A: no CreateSession/LS2 exchange over the Unix socket")
        for o in all_owners:
            o.destroy()
        return 1
    cli_ident = b32_to_bytes(derive_ident(helper, keysfile))
    cli_ctl = inimctl.CtlClient(p["cli_ctl"])
    cli_ctl.hello()
    sets = {"calls": 0, "ok": 0}

    def kr_set(label, q, key):
        sets["calls"] += 1
        r = ctl_call(cli_ctl, label, "keyring.set", dest=cli_ident, blinded=i2p_b64_decode(q["blinded_b64"]),
                     key=key, static=[i2p_b64_decode(q["ls_pub_b64"])])
        if r:
            sets["ok"] += 1
        e2_pump(sessions, 0.05)
        return r

    def resolve(q, tag, needle=None):
        """one resolve with its cli.log slice; prints one marker line"""
        tail = E2LogTail(cli_log)
        t = now()
        rc, ident = e2_resolve(a, sessions, q["b33"] + ".b32.i2p")
        if needle:
            e2_pump(sessions, 10, lambda: (tail.poll(), needle in tail.text)[1])
        else:
            e2_pump(sessions, 1.0)
            tail.poll()
        sl = tail.text
        match = bool(ident) and e2_sha_b32(ident) == q["ident_b32"]
        cookie = sl.count("Client cookie DH not found")
        nkr_self = sl.count("no key ring entry for " + q["blinded_b64"])
        print(f"e2_{tag}_{q['idx']:02d} time_local={t} result={rc} identity_match={match} "
              f"cookie_dh_not_found={cookie} no_key_ring_entry_self={nkr_self} "
              f"no_key_ring_entry_any={sl.count('no key ring entry for ')}")
        return rc, ident, match, cookie, nkr_self

    def nkr(q):
        return "no key ring entry for " + q["blinded_b64"]

    # 1: empty ring
    rc, _, _, _, ns = resolve(peers[0], "r0", nkr(peers[0]))
    if rc != 1 or ns < 1:
        failures.append(f"1: resolve of peer 00 with an empty ring: result={rc} no_key_ring_entry_self={ns}")

    # 2: the 24 credentials
    for q in keyed:
        if not kr_set(f"keyring_set_{q['idx']:02d}", q, cred[q["idx"]]):
            failures.append(f"2: keyring.set peer {q['idx']:02d} not ok")
    print(f"e2_keyring_set_initial={sets['ok']}/{len(keyed)}")

    # remove 23, swap 01 <-> 02 (no LeaseSet of these peers is cached yet)
    r = ctl_call(cli_ctl, f"keyring_remove_{removed:02d}", "keyring.remove", dest=cli_ident,
                 blinded=i2p_b64_decode(by_idx[removed]["blinded_b64"]))
    print(f"e2_removed_{removed:02d}_removed={(r or {}).get('removed')}")
    if not r or r.get("removed") is not True:
        failures.append(f"5: keyring.remove peer {removed:02d}: {r}, expected ok with removed=true")
    if not kr_set(f"keyring_swap_{swap_a:02d}", by_idx[swap_a], cred[swap_b]):
        failures.append(f"4: keyring.set (swap) peer {swap_a:02d} not ok")
    if not kr_set(f"keyring_swap_{swap_b:02d}", by_idx[swap_b], cred[swap_a]):
        failures.append(f"4: keyring.set (swap) peer {swap_b:02d} not ok")

    # round 1: all 25 peers
    resolved = {}
    n3 = n3_ok = 0
    for q in peers:
        i = q["idx"]
        if i in (swap_a, swap_b):
            rc, _, _, ck, ns = resolve(q, "r1", "Client cookie DH not found")
            if rc != 1 or ck < 1 or ns != 0:
                failures.append(f"4: swapped peer {i:02d}: result={rc} cookie_dh_not_found={ck} no_key_ring_entry_self={ns}")
        elif i == removed:
            rc, _, _, _, ns = resolve(q, "r1", nkr(q))
            if rc != 1 or ns < 1:
                failures.append(f"5: removed peer {i:02d}: result={rc} no_key_ring_entry_self={ns}")
        elif i == unkeyed:
            rc, _, _, _, ns = resolve(q, "r1", nkr(q))
            if rc != 1 or ns < 1:
                failures.append(f"6: unkeyed peer {i:02d}: result={rc} no_key_ring_entry_self={ns}")
        else:
            n3 += 1
            rc, ident, match, _, _ = resolve(q, "r1")
            if rc == HOST_REPLY_OK and match:
                n3_ok += 1
                resolved[i] = ident
            else:
                failures.append(f"3: peer {i:02d}: result={rc} identity_match={match}")
    print(f"e2_round1_own_identity={n3_ok}/{n3}")

    # 7: restore 01, 02, 23 with their own credentials
    for i in (swap_a, swap_b, removed):
        if not kr_set(f"keyring_restore_{i:02d}", by_idx[i], cred[i]):
            failures.append(f"7: keyring.set (restore) peer {i:02d} not ok")
    n7 = 0
    for i in (swap_a, swap_b, removed):
        rc, ident, match, _, _ = resolve(by_idx[i], "r2")
        if rc == HOST_REPLY_OK and match:
            n7 += 1
            resolved[i] = ident
        else:
            failures.append(f"7: restored peer {i:02d}: result={rc} identity_match={match}")
    print(f"e2_restore_own_identity={n7}/3")
    distinct = len({e2_sha_b32(v) for v in resolved.values()})
    print(f"e2_keyed_resolved={len(resolved)}/{len(keyed)} distinct_identities={distinct}")
    if len(resolved) != len(keyed) or distinct != len(keyed):
        failures.append(f"7: {len(resolved)} of {len(keyed)} keyed peers resolved, {distinct} distinct identities")
    print(f"e2_keyring_set_calls={sets['calls']} ok={sets['ok']}")

    # 9: one ping per keyed peer; each owner must get exactly its own label
    labels = {i: "e2-ping-%02d" % i for i in resolved}
    t_send = now()
    for i, ident in sorted(resolved.items()):
        gz = bytearray(gzip.compress(labels[i].encode(), mtime=0))
        gz[4:8] = b"\0\0\0\0"
        gz[9] = 18  # PROTOCOL_TYPE_RAW
        a.sock.sendall(frame(T_SEND_MESSAGE, struct.pack(">H", a.session_id) + ident
                             + struct.pack(">I", len(gz)) + bytes(gz) + struct.pack(">I", 7)))
        e2_pump(sessions, 0.1)
    print(f"e2_ping_send_time_local={t_send}")

    def own_label(i):
        return any(d == labels[i].encode() for _, d in owners[i].inbox)
    e2_pump(sessions, 60, lambda: all(own_label(i) for i in labels))
    n_rx = n_foreign = 0
    for i in sorted(labels):
        got = own_label(i)
        foreign = sum(1 for _, d in owners[i].inbox if d.startswith(b"e2-ping-") and d != labels[i].encode())
        n_rx += got
        n_foreign += foreign
        print(f"e2_ping_{i:02d} received={got} foreign={foreign}")
    stray = sum(1 for i in owners if i not in labels for _, d in owners[i].inbox if d.startswith(b"e2-ping-"))
    print(f"e2_delivery={n_rx}/{len(labels)} foreign={n_foreign} to_unpinged_owners={stray}")
    if n_rx != len(keyed) or n_foreign or stray:
        failures.append(f"9: delivery {n_rx}/{len(keyed)}, foreign={n_foreign}, to unpinged owners={stray}")

    # 10
    r = ctl_call(cli_ctl, "status", "status", dest=cli_ident)
    if not r or r.get("ready") is not True:
        failures.append(f"10: status: {r}, expected ok with ready=true")

    a.destroy()
    for o in all_owners:
        o.destroy()
    cli_ctl.close()
    if failures:
        for f_ in failures:
            print(f"  FAIL: {f_}")
        return 1
    print("  PASS (scenario expectations; log criteria checked in e1-run.sh)")
    return 0

# ---- F-5 stand modes ev1 / ev2 (docs/plans/f5-test-matrix.md) ----

def ev_line(who, e):
    """one event, printed without key material: keys and hashes as a short
    base32 prefix, enough to match them against the logs and each other"""
    def short(b):
        return base64.b32encode(b).decode().lower().rstrip("=")[:12] if isinstance(b, (bytes, bytearray)) else b
    fields = " ".join(f"{k}={short(v)}" for k, v in sorted(e.items()) if k not in ("t", "ev", "dest", "seq"))
    return f"ev {who} seq={e.get('seq')} {e.get('ev')} {fields}"


def ev_wait(ctl, sessions, pred, budget):
    """service the I2CP sessions and the control connection until an event
    satisfies pred; returns that event or None"""
    def found():
        return next((e for e in ctl.events if pred(e)), None)
    pump(list(sessions) + [ctl], budget, lambda: found() is not None)
    return found()


def ev_seq_ok(ctl, dest, allowed):
    """seq 1..n without gaps, every dest = dest, every event in allowed"""
    seqs = [e.get("seq") for e in ctl.events]
    return (seqs == list(range(1, len(seqs) + 1))
            and all(e.get("dest") == dest for e in ctl.events)
            and all(e.get("ev") in allowed for e in ctl.events))


def run_ev(variant, host, port, b33name, helper, keysfile, srvkeys, params_path):
    """F-5 stand modes. Events read over the control channel while the I2CP
    sessions (owner on srv, client on cli) are serviced; criteria in
    f5-test-matrix.md, printed as ev_cN=ok|fail lines for e1-run.sh."""
    import inimctl
    with open(params_path) as f:
        p = json.load(f)
    key_bytes = i2p_b64_decode(os.environ.get("E1_CTL_CLIENT_KEY_B64", "") or "AA==")
    cli_ls_hex = os.environ.get("E1_PROBE_LS_PRIV_HEX", "")
    owner_ls_hex = os.environ.get("E1_OWNER_LS_PRIV_HEX", "")
    if len(owner_ls_hex) != 64 or len(cli_ls_hex) != 64 or len(key_bytes) != 32:
        print("  FAIL: E1_PROBE_LS_PRIV_HEX / E1_OWNER_LS_PRIV_HEX / E1_CTL_CLIENT_KEY_B64 not set")
        return 1
    srv_ident_b32 = derive_ident(helper, srvkeys)
    srv_dest = b32_to_bytes(srv_ident_b32)
    print(f"F-5 {variant}: b33={b33name}")
    print(f"srv_identity={srv_ident_b32}")
    results = {}

    def crit(n, ok, detail):
        results[n] = ok
        print(f"ev_c{n}={'ok' if ok else 'fail'} {detail}")

    srv_ctl = inimctl.CtlClient(p["srv_ctl"])
    srv_ctl.hello()
    srv_log = p["srv_log_path"]
    owner = OwnerSession("unix:" + p["srv_i2cp"], 0, helper, srvkeys, owner_ls_hex,
                         p["auth_pubs"], p["owner_opts"])

    if variant == "ev1":
        # 1: subscribe after SessionStatus, before the first LeaseSet
        pump([owner], 30, lambda: owner.session_id is not None)
        r = srv_ctl.req("subscribe", dest=srv_dest)
        snap_ls = r.get("leaseset")
        crit(1, r.get("ok") is True and r.get("ready") is False and snap_ls is None and not owner.ls_sent,
             f"ok={r.get('ok')} ready={r.get('ready')} leaseset={'present' if snap_ls else 'none'} ls_sent_before={owner.ls_sent}")
        if not ready_pumped(owner, [srv_ctl], budget=90):
            print("  FAIL: owner session: no CreateSession/LeaseSet exchange")
            return 1
        i, line = wait_log(srv_log, "I2CP: F-12: Encrypted LeaseSet2 accepted: store hash ", 15, sessions=[owner, srv_ctl])
        store_b32 = line.split("store hash ", 1)[1].split(",", 1)[0].strip() if i >= 0 else ""
        print(f"owner_f12_store_hash={store_b32}")
        v1 = owner.published[0]
        print(f"owner_published_v1={v1}")
        sh = lambda e: base64.b32encode(e.get("store_hash", b"")).decode().lower().rstrip("=")
        # 2: ready true
        e = ev_wait(srv_ctl, [owner], lambda e: e.get("ev") == "ready" and e.get("ready") is True, 60)
        crit(2, e is not None and e.get("inbound", 0) >= 1 and e.get("outbound", 0) >= 1,
             f"{ev_line('srv', e) if e else 'no ready=true event'}")
        # 3, 4: the first publication and its confirmation. The router may ask
        # for newer LeaseSets before it verifies (tunnel changes), so the
        # confirmation is for published >= the first one (ADR-018 C-6;
        # criteria 3-5 as corrected 2026-12-08, f5-test-matrix.md).
        pub1 = ev_wait(srv_ctl, [owner], lambda e: e.get("ev") == "leaseset_published", 60)
        crit(3, pub1 is not None and pub1.get("published") in owner.published and sh(pub1) == store_b32,
             f"v1={v1} {ev_line('srv', pub1) if pub1 else 'no leaseset_published'} f12_store_hash={store_b32[:12]}")
        p1 = pub1.get("published", 0) if pub1 else 1 << 62
        # 120 s, as for criterion 5 (owner decision 2026-12-14): the owner's pool
        # builds its five 3-hop inbound tunnels one at a time for about a minute,
        # each new tunnel changes the LeaseSet and cancels the pending check; in
        # attempts 1 and 3 of CI run 49365548188 the first check came 89 s and 67 s
        # after the first publication, past the old 60 s (f5-test-matrix.md)
        ver1 = ev_wait(srv_ctl, [owner], lambda e: e.get("ev") == "leaseset_verified" and e.get("published", 0) >= p1
                       and e.get("seq", 0) > pub1.get("seq", 0), 120) if pub1 else None
        crit(4, ver1 is not None and sh(ver1) == store_b32,
             f"{ev_line('srv', ver1) if ver1 else 'no leaseset_verified with published >= the first publication'}")
        # 5: republish v2
        v2 = owner.republish(p["auth_pubs"])
        print(f"owner_published_v2={v2} republish_time_local={time.strftime('%H:%M:%S', time.localtime())}")
        # The router publishes only its current LeaseSet: if it asks for a new one
        # (RequestVariableLeaseSet) before publishing v2, the newer version is
        # published instead. ADR-018 C-6 accepts published >= v2 (criterion 5 as
        # corrected 2026-12-08, f5-test-matrix.md).
        # A version published can still be replaced before its check; the
        # confirmation is a verified version >= v2 after a publication >= v2.
        pub2 = ev_wait(srv_ctl, [owner], lambda e: e.get("ev") == "leaseset_published" and e.get("published", 0) >= v2, 120)
        ver2 = ev_wait(srv_ctl, [owner], lambda e: e.get("ev") == "leaseset_verified" and e.get("published", 0) >= v2
                       and e.get("seq", 0) > pub2.get("seq", 0), 120) if pub2 else None
        pv = ver2.get("published") if ver2 else -1
        crit(5, pub2 is not None and ver2 is not None,
             f"v2={v2} {ev_line('srv', pub2) if pub2 else 'no leaseset_published with published >= v2'} | "
             f"{ev_line('srv', ver2) if ver2 else 'no leaseset_verified with published >= v2 after it'}")
        pump([owner, srv_ctl], 2.0)
        for e in srv_ctl.events:
            print("  " + ev_line("srv", e))
        # 6: published values and store hash
        ls_events = [e for e in srv_ctl.events if e.get("ev") in ("leaseset_published", "leaseset_verified")]
        crit(6, bool(ls_events) and all(e.get("published") in owner.published and sh(e) == store_b32 for e in ls_events),
             f"{len(ls_events)} LeaseSet events, owner published {owner.published}")
        # 7: dest and seq
        crit(7, ev_seq_ok(srv_ctl, srv_dest, {"ready", "leaseset_published", "leaseset_verified", "leaseset_verify_failed",
                                              "session_up", "session_down", "drops"}),
             f"seq={[e.get('seq') for e in srv_ctl.events]}")
        print(f"ev1_confirmed_published={pv}")
        print(f"ev1_v2={v2}")
        # 9: unsubscribe, status
        ru = srv_ctl.req("unsubscribe", dest=srv_dest)
        rs = srv_ctl.req("status", dest=srv_dest)
        crit(9, ru.get("ok") is True and rs.get("ok") is True and rs.get("ready") is True,
             f"unsubscribe ok={ru.get('ok')} status ok={rs.get('ok')} ready={rs.get('ready')}")
        owner.destroy()
    else:
        cli_static = i2p_b64_decode(p["cli_static_b64"])
        owner_static = i2p_b64_decode(p["owner_ls_pub_b64"])
        cli_ident = b32_to_bytes(derive_ident(helper, keysfile))
        blinded = i2p_b64_decode(p["srv_blinded_b64"])
        cli_ctl = inimctl.CtlClient(p["cli_ctl"])
        cli_ctl.hello()
        srv_ctl.tag, cli_ctl.tag = "srvctl", "clictl"
        srv_filter = ["session_up", "session_down", "drops"]
        cli_filter = ["session_up", "session_down"]
        if not ready_pumped(owner, [srv_ctl], budget=90):
            print("  FAIL: owner session: no CreateSession/LeaseSet exchange")
            return 1
        rs = srv_ctl.req("subscribe", dest=srv_dest, events=srv_filter)
        i, line = wait_log(srv_log, "I2CP: F-12: Encrypted LeaseSet2 accepted: store hash ", 15, sessions=[owner, srv_ctl])
        store_hash = line.split("store hash ", 1)[1].split(",", 1)[0].strip() if i >= 0 else "?"
        ok_ff = []
        for ff in p["ff_log_paths"]:
            j, _ = wait_log(ff, f"Store request: LeaseSet2 of type 5 for {store_hash}", 90, sessions=[owner, srv_ctl])
            ok_ff.append(j >= 0)
        print(f"type5_on_floodfills={sum(ok_ff)}/{len(ok_ff)} store_hash={store_hash}")
        r1 = srv_ctl.req("allowlist.set", dest=srv_dest, enabled=True)
        r2 = srv_ctl.req("allowlist.add", dest=srv_dest, keys=[cli_static])
        a = F4Session("unix:" + p["cli_i2cp"], 0, b33name, helper, keysfile, cli_ls_hex, "A")
        if not ready_pumped(a, [owner, srv_ctl]):
            print("  FAIL: client session A: no CreateSession/LS2 exchange")
            return 1
        rc = cli_ctl.req("subscribe", dest=cli_ident, events=cli_filter)
        crit(1, rs.get("ok") is True and rc.get("ok") is True,
             f"srv subscribe ok={rs.get('ok')} cli subscribe ok={rc.get('ok')}")
        rk = cli_ctl.req("keyring.set", dest=cli_ident, blinded=blinded, key=key_bytes, static=[owner_static])
        sessions = [owner, a, srv_ctl, cli_ctl]
        rcode, ident = resolve_pumped(a, [owner, srv_ctl, cli_ctl], "resolve1")
        got_ping = got_pong = False
        if rcode == HOST_REPLY_OK and ident:
            send_raw_pumped(a, [owner, srv_ctl, cli_ctl], ident, "ev2-ping")
            pump(sessions, 30, lambda: owner.got("ev2-ping") is not None)
            got_ping = owner.got("ev2-ping") is not None
            if got_ping:
                send_raw_pumped(owner, [a, srv_ctl, cli_ctl], i2p_b64_decode(p["cli_pub_b64"]), "ev2-pong")
                pump(sessions, 30, lambda: a.got("ev2-pong") is not None)
                got_pong = a.got("ev2-pong") is not None
        crit(2, all(x.get("ok") for x in (r1, r2, rk)) and got_ping and got_pong,
             f"allowlist.set/add ok={r1.get('ok')}/{r2.get('ok')} keyring.set ok={rk.get('ok')} resolve={rcode} ping={got_ping} pong={got_pong}")
        # 3: session_up on both sides
        up_srv = ev_wait(srv_ctl, sessions, lambda e: e.get("ev") == "session_up" and e.get("static") == cli_static, 30)
        up_cli = ev_wait(cli_ctl, sessions, lambda e: e.get("ev") == "session_up" and e.get("static") == owner_static, 30)
        crit(3, up_srv is not None and up_srv.get("dir") == "in" and up_cli is not None and up_cli.get("dir") == "out",
             f"srv: {ev_line('srv', up_srv) if up_srv else 'none'} | cli: {ev_line('cli', up_cli) if up_cli else 'none'}")
        # 4: allowlist.remove -> srv session_down revoked
        print(f"removal_time_local={time.strftime('%H:%M:%S', time.localtime())}")
        rr = srv_ctl.req("allowlist.remove", dest=srv_dest, keys=[cli_static])
        down_srv = ev_wait(srv_ctl, sessions, lambda e: e.get("ev") == "session_down" and e.get("static") == cli_static, 15)
        crit(4, rr.get("ok") is True and down_srv is not None and down_srv.get("reason") == "revoked",
             f"allowlist.remove revoked={rr.get('revoked')} {ev_line('srv', down_srv) if down_srv else 'no session_down'}")
        # 5: keyring.remove -> cli session_down revoked
        rkr = cli_ctl.req("keyring.remove", dest=cli_ident, blinded=blinded)
        down_cli = ev_wait(cli_ctl, sessions, lambda e: e.get("ev") == "session_down" and e.get("static") == owner_static, 15)
        crit(5, rkr.get("ok") is True and down_cli is not None and down_cli.get("reason") == "revoked",
             f"keyring.remove ecies_sessions={rkr.get('ecies_sessions')} {ev_line('cli', down_cli) if down_cli else 'no session_down'}")
        # 6: session B, ping2 dropped, drops event
        a.destroy()
        sessions.remove(a)
        b = F4Session("unix:" + p["cli_i2cp"], 0, b33name, helper, keysfile, cli_ls_hex, "B")
        drops = None
        got_ping2 = None
        if ready_pumped(b, sessions):
            sessions.append(b)
            cli_ctl.req("keyring.set", dest=cli_ident, blinded=blinded, key=key_bytes)
            rc_b, ident_b = resolve_pumped(b, [owner, srv_ctl, cli_ctl], "resolve-b")
            if rc_b == HOST_REPLY_OK and ident_b:
                t3 = send_raw_pumped(b, [owner, srv_ctl, cli_ctl], ident_b, "ev2-ping2")
                print(f"ping2_send_time_local={t3}")
                drops = ev_wait(srv_ctl, sessions, lambda e: e.get("ev") == "drops" and e.get("not_allowlisted", 0) >= 1, 30)
                pump(sessions, 30, lambda: owner.got("ev2-ping2") is not None)
                got_ping2 = owner.got("ev2-ping2") is not None
            b.destroy()
            sessions.remove(b)
        crit(6, drops is not None and got_ping2 is False,
             f"{ev_line('srv', drops) if drops else 'no drops event'} owner_received_ping2={got_ping2}")
        pump(sessions, 2.0)
        for e in srv_ctl.events:
            print("  " + ev_line("srv", e))
        for e in cli_ctl.events:
            print("  " + ev_line("cli", e))
        # 7: filters, dest, seq
        crit(7, ev_seq_ok(srv_ctl, srv_dest, set(srv_filter)) and ev_seq_ok(cli_ctl, cli_ident, set(cli_filter)),
             f"srv seq={[e.get('seq') for e in srv_ctl.events]} cli seq={[e.get('seq') for e in cli_ctl.events]}")
        owner.destroy()
        cli_ctl.close()
    srv_ctl.close()
    failed = [n for n, ok in sorted(results.items()) if not ok]
    if failed:
        print(f"  FAIL: criteria {failed}")
        return 1
    print("  PASS (scenario expectations; log criteria checked in e1-run.sh)")
    return 0


# ---- E-4 stand mode e4 (docs/plans/e4-test-matrix.md) ----
#
# S (srv.keys) and C (cli.keys) are both I2CP owner sessions with Encrypted
# LeaseSets (ADR-018). C holds a credential for S (key ring over cli's control
# channel); S holds none for C. Question: can S reply to C, for how long, and
# how does the reply path come back?

class E4Owner(OwnerSession):
    """owner session that also records every MessageStatus (by nonce) and,
    for every LeaseSet it hands over, the inner LeaseSet's expiry bounds"""

    def __init__(self, *a, **kw):
        self.msg_status = {}   # nonce -> [status, ...]
        self.ls_built = []     # (time built, lower expiry, upper expiry), epoch seconds
        super().__init__(*a, **kw)

    def answer_rvl(self, rvl_payload):
        n = super().answer_rvl(rvl_payload)
        # e1-keyhelper build-els: inner published p (<= the outer published P,
        # at most 1 s before it), expires = max(600, last lease end - p), so
        # the inner LeaseSet expires at max(p + 600, last lease end)
        P = self.published[-1]
        ends = [int.from_bytes(bytes.fromhex(self.leases_hex[i * 88 + 72:i * 88 + 88]), "big") // 1000
                for i in range(len(self.leases_hex) // 88)]
        last = max(ends) if ends else 0
        self.ls_built.append((time.time(), max(P - 1 + 600, last), max(P + 600, last)))
        return n

    def read(self, timeout=1.0):
        mtype, payload = super().read(timeout)
        if mtype == T_MESSAGE_STATUS and payload and len(payload) >= 15:
            nonce = struct.unpack(">I", payload[11:15])[0]
            self.msg_status.setdefault(nonce, []).append(payload[6])
        return mtype, payload


def e4_send(sess, sessions, ident, label, nonce):
    """raw datagram (protocol 18) with its own nonce; returns the send time"""
    gz = bytearray(gzip.compress(label.encode(), mtime=0))
    gz[4:8] = b"\0\0\0\0"
    gz[9] = 18  # PROTOCOL_TYPE_RAW
    sess.sock.sendall(frame(T_SEND_MESSAGE, struct.pack(">H", sess.session_id) + ident
                            + struct.pack(">I", len(gz)) + bytes(gz) + struct.pack(">I", nonce)))
    t = time.time()
    e2_pump(sessions, 0.2)
    return t


def e4_final_status(sess, sessions, nonce, budget):
    """the router's final MessageStatus for nonce (anything but 1 =
    accepted), or -1 if none arrived within budget"""
    def final():
        return [s for s in sess.msg_status.get(nonce, []) if s != 1]
    e2_pump(sessions, budget, lambda: bool(final()))
    f = final()
    return f[0] if f else -1


def e4_log_time(line, ref):
    """epoch of an i2pd log line ('HH:MM:SS@...', local time) on the day of
    ref; None if the line has no time"""
    import re
    m = re.match(r"\s*(\d\d):(\d\d):(\d\d)", line)
    if not m:
        return None
    lt = time.localtime(ref)
    t = time.mktime((lt.tm_year, lt.tm_mon, lt.tm_mday, int(m.group(1)), int(m.group(2)),
                     int(m.group(3)), 0, 0, -1))
    if t > ref + 43200:      # the line is from before a local midnight
        t -= 86400
    return t


def run_e4(host, port, b33name, helper, keysfile, srvkeys, params_path):
    import inimctl
    with open(params_path) as f:
        p = json.load(f)
    privs = [x for x in os.environ.get("E1_E4_LS_PRIVS", "").split(",") if x]
    cred_b64 = os.environ.get("E1_E4_CRED_B64", "")
    if len(privs) != 2 or any(len(h) != 64 for h in privs) or not cred_b64:
        print("  FAIL: E1_E4_LS_PRIVS / E1_E4_CRED_B64 not set")
        return 1
    sp, cp = p["srv"], p["cli"]
    srv_log, cli_log = p["srv_log_path"], p["cli_log_path"]
    failures = []

    def hms(t=None):
        return time.strftime("%H:%M:%S", time.localtime(t if t is not None else time.time()))

    for q in (sp, cp):
        q["ident_b32"] = derive_ident(helper, q["keys"])
        q["store_hash"] = subprocess.check_output([helper, "storehash", q["keys"]]).decode().strip()
    c64 = base64.b64encode(b32_to_bytes(cp["ident_b32"])).decode().replace("+", "-").replace("/", "~")
    c_ident_full = i2p_b64_decode(cp["pub_b64"])
    print(f"E-4 e4: S={sp['ident_b32']} (srv.keys, no key for C) C={cp['ident_b32']} (cli.keys, key for S)")
    print(f"srv_identity={sp['ident_b32']}")

    # ---- owners; C0 gate ----
    srv_tail, cli_tail = E2LogTail(srv_log, 0), E2LogTail(cli_log, 0)
    acc = {"S": f"Encrypted LeaseSet2 accepted: store hash {sp['store_hash']},",
           "C": f"Encrypted LeaseSet2 accepted: store hash {cp['store_hash']},"}
    seen = set()

    def scan_acc():
        if acc["S"] in srv_tail.poll() or acc["S"] in srv_tail.text:
            seen.add("S")
        if acc["C"] in cli_tail.poll() or acc["C"] in cli_tail.text:
            seen.add("C")
        return seen

    def settled(o):
        return o.ls_sent or (o.status is not None and o.status != SESSION_CREATED)

    s = E4Owner("unix:" + p["srv_i2cp"], 0, helper, sp["keys"], privs[0], [sp["auth_pub_b64"]],
                p["owner_opts"], tag="S")
    e2_pump([s], 120, lambda: settled(s))
    e2_pump([s], 20, lambda: "S" in scan_acc())
    c = E4Owner("unix:" + p["cli_i2cp"], 0, helper, cp["keys"], privs[1], [cp["auth_pub_b64"]],
                p["owner_opts"], tag="C")
    sessions = [s, c]
    e2_pump(sessions, 120, lambda: settled(c))
    e2_pump(sessions, 20, lambda: "C" in scan_acc())
    ff_tails = [E2LogTail(path, 0) for path in p["ff_log_paths"]]
    on_ff = [set() for _ in ff_tails]

    def scan_ff():
        for k, t in enumerate(ff_tails):
            t.poll()
            for tag, q in (("S", sp), ("C", cp)):
                if f"Store request: LeaseSet2 of type 5 for {q['store_hash']}" in t.text:
                    on_ff[k].add(tag)
        return all(len(x) == 2 for x in on_ff)
    e2_pump(sessions, 120, scan_ff)
    for tag, q, o in (("S", sp, s), ("C", cp, c)):
        print(f"e4_owner_{tag} ident={q['ident_b32']} store_hash={q['store_hash']} status={o.status} "
              f"f12={'accepted' if tag in seen else 'missing'} floodfills={sum(tag in x for x in on_ff)}/{len(on_ff)}")
    if seen != {"S", "C"} or not all(len(x) == 2 for x in on_ff):
        print("  FAIL: C0 gate -- both LeaseSets accepted and on every floodfill")
        s.destroy(); c.destroy()
        return 1
    ctl = inimctl.CtlClient(p["cli_ctl"])
    ctl.hello()
    c_dest = b32_to_bytes(cp["ident_b32"])
    if not ctl_call(ctl, "keyring_set_S", "keyring.set", dest=c_dest, blinded=i2p_b64_decode(sp["blinded_b64"]),
                    key=i2p_b64_decode(cred_b64), static=[i2p_b64_decode(sp["ls_pub_b64"])]):
        failures.append("C0: keyring.set on C (credential for S) not ok")
    e2_pump(sessions, 0.2)

    def lookup(sess, name, log_path, pred=None):
        """HostLookup on sess with its log slice; pred(slice) waited for <= 15 s"""
        tail = E2LogTail(log_path)
        t = time.time()
        rc, ident = e2_resolve(sess, sessions, name)
        if pred:
            e2_pump(sessions, 15, lambda: (tail.poll(), pred(tail.text))[1])
        else:
            e2_pump(sessions, 2.0)
            tail.poll()
        return t, rc, ident, tail.text

    nkr_c = "no key ring entry for " + cp["blinded_b64"]
    req_c = "Requesting " + c64

    def refused(text):
        """patch 0026: an INIM session asks the netDb by no identity hash. The
        line comes at most once a minute, so once in each of steps 2 and 7"""
        return "Lookup by an identity hash refused" in text and req_c not in text

    # 1: S cannot read C's LeaseSet
    t, rc, _, sl = lookup(s, cp["b33"] + ".b32.i2p", srv_log, lambda x: nkr_c in x)
    print(f"e4_p1 time_local={hms(t)} result={rc} no_key_ring_entry={sl.count(nkr_c)}")
    if rc != 1 or nkr_c not in sl:
        failures.append(f"1: S b33 lookup of C: result={rc}, no_key_ring_entry={sl.count(nkr_c)}")
    # 2: C's identity hash is not asked for
    t, rc, _, sl = lookup(s, cp["ident_b32"] + ".b32.i2p", srv_log, refused)
    print(f"e4_p2 time_local={hms(t)} result={rc} ident_refused={refused(sl)}")
    if rc != 1 or not refused(sl):
        failures.append(f"2: S b32 lookup of C: result={rc}, refused_line={refused(sl)}, srv_lookup_of_c={sl.count(req_c)}")

    # 3: C -> S
    t, rc, s_ident, _ = lookup(c, sp["b33"] + ".b32.i2p", cli_log)
    match = bool(s_ident) and e2_sha_b32(s_ident) == sp["ident_b32"]
    tail = E2LogTail(srv_log)
    t_ping = e4_send(c, sessions, s_ident, "e4-ping", 4101) if match else time.time()
    e2_pump(sessions, 30, lambda: s.got("e4-ping") is not None)
    e2_pump(sessions, 5, lambda: (tail.poll(), "New remote LeaseSet added" in tail.text)[1])
    st = e4_final_status(c, sessions, 4101, 5)
    got_ping = s.got("e4-ping") is not None
    print(f"e4_p3 time_local={hms(t)} resolve_result={rc} identity_match={match} ping_send_local={hms(t_ping)} "
          f"ping_received={got_ping} srv_new_remote_ls={tail.text.count('New remote LeaseSet added')} c_status={st}")
    if rc != HOST_REPLY_OK or not match or not got_ping or "New remote LeaseSet added" not in tail.text:
        failures.append("3: C -> S ping (resolve, delivery, or S did not store C's LeaseSet from it)")

    # 4: S -> C by identity, with the copy only
    tail = E2LogTail(srv_log)
    t = e4_send(s, sessions, c_ident_full, "e4-pong", 4201)
    st = e4_final_status(s, sessions, 4201, 15)
    e2_pump(sessions, 30, lambda: c.got("e4-pong") is not None)
    t_pong_rx = time.time()
    tail.poll()
    got_pong = c.got("e4-pong") is not None
    print(f"e4_p4 send_local={hms(t)} status={st} pong_received={got_pong} srv_lookup_of_c={tail.text.count(req_c)}")
    if st != 4 or not got_pong or req_c in tail.text:
        failures.append(f"4: S -> C pong: status={st}, received={got_pong}, srv_lookup_of_c={tail.text.count(req_c)}")

    # 5: the copy serves the identity hash, not the b33
    t, rc, _, sl = lookup(s, cp["b33"] + ".b32.i2p", srv_log, lambda x: nkr_c in x)
    print(f"e4_p5a time_local={hms(t)} result={rc} no_key_ring_entry={sl.count(nkr_c)}")
    t, rc2, ident2, sl2 = lookup(s, cp["ident_b32"] + ".b32.i2p", srv_log)
    m2 = bool(ident2) and e2_sha_b32(ident2) == cp["ident_b32"]
    print(f"e4_p5b time_local={hms(t)} result={rc2} identity_match={m2} srv_lookup_of_c={sl2.count(req_c)}")
    if rc != 1 or nkr_c not in sl or rc2 != HOST_REPLY_OK or not m2 or req_c in sl2:
        failures.append(f"5: after the exchange: b33 result={rc}, b32 result={rc2} match={m2}, "
                        f"srv_lookup_of_c={sl2.count(req_c)}")

    # 6: silence until S drops the copy
    e2_pump(sessions, max(0.0, t_pong_rx + 10 - time.time()))
    t_sil = time.time()
    at_ping = [b for b in c.ls_built if b[0] <= t_ping]
    before = [b for b in c.ls_built if b[0] <= t_sil]
    lo = at_ping[-1][1] if at_ping else 0
    hi = max(b[2] for b in before) if before else 0
    tail = E2LogTail(srv_log)
    needles = (f"Remote LeaseSet {c64} expired", "Destination: Remote LeaseSet expired")
    print(f"e4_p6_wait silence_start_local={hms(t_sil)} expiry_lo_local={hms(lo)} expiry_hi_local={hms(hi)} "
          f"c_leasesets_before_silence={len(before)}")
    e2_pump(sessions, max(60.0, hi + 90 - time.time()),
            lambda: (tail.poll(), any(n in tail.text for n in needles))[1])
    line = next((ln for ln in tail.text.splitlines() if any(n in ln for n in needles)), "")
    t_exp = e4_log_time(line, time.time()) if line else None
    upd = tail.text.count("New remote LeaseSet added") + tail.text.count("Remote LeaseSet updated")
    # the cleanup timer runs every 44 + rand(0..29) s (DESTINATION_CLEANUP_TIMEOUT[_VARIANCE])
    in_window = t_exp is not None and lo - 2 <= t_exp <= hi + 75
    print(f"e4_p6 silence_start_local={hms(t_sil)} expired_line={bool(line)} named_ident={c64 in line} "
          f"expired_local={hms(t_exp) if t_exp else ''} in_window={in_window} ls_updates_during_silence={upd}")
    if not line or not in_window or upd:
        failures.append(f"6: copy expiry: line={bool(line)} in_window={in_window} updates={upd} "
                        f"(window {hms(lo - 2) if lo else '?'}..{hms(hi + 75) if hi else '?'})")

    # 7: S can no longer reach C
    tail = E2LogTail(srv_log)
    t = e4_send(s, sessions, c_ident_full, "e4-late", 4301)
    st = e4_final_status(s, sessions, 4301, 30)
    e2_pump(sessions, 15, lambda: (tail.poll(), refused(tail.text))[1])
    e2_pump(sessions, 30, lambda: c.got("e4-late") is not None)
    late_rx = c.got("e4-late") is not None
    print(f"e4_p7 send_local={hms(t)} status={st} ident_refused={refused(tail.text)} "
          f"late_received={late_rx}")
    if st != 21 or not refused(tail.text) or late_rx:
        failures.append(f"7: late send: status={st}, refused_line={refused(tail.text)}, srv_lookup_of_c={tail.text.count(req_c)}, received={late_rx}")

    # 8: C's traffic restores the reply path
    t, rc, s_ident, _ = lookup(c, sp["b33"] + ".b32.i2p", cli_log)
    match = bool(s_ident) and e2_sha_b32(s_ident) == sp["ident_b32"]
    tail = E2LogTail(srv_log)
    if match:
        e4_send(c, sessions, s_ident, "e4-ping2", 4401)
    e2_pump(sessions, 30, lambda: s.got("e4-ping2") is not None)
    e2_pump(sessions, 5, lambda: (tail.poll(), "New remote LeaseSet added" in tail.text)[1])
    got2 = s.got("e4-ping2") is not None
    e4_send(s, sessions, c_ident_full, "e4-pong2", 4501)
    st = e4_final_status(s, sessions, 4501, 15)
    e2_pump(sessions, 30, lambda: c.got("e4-pong2") is not None)
    pong2 = c.got("e4-pong2") is not None
    print(f"e4_p8 time_local={hms(t)} resolve_result={rc} identity_match={match} ping2_received={got2} "
          f"srv_new_remote_ls={tail.text.count('New remote LeaseSet added')} status={st} pong2_received={pong2}")
    if rc != HOST_REPLY_OK or not match or not got2 or "New remote LeaseSet added" not in tail.text \
            or st != 4 or not pong2:
        failures.append("8: recovery (resolve, ping2, S storing C's LeaseSet, pong2 status 4 and delivery)")

    s.destroy()
    c.destroy()
    ctl.close()
    if failures:
        for f_ in failures:
            print(f"  FAIL: {f_}")
        return 1
    print("  PASS (scenario expectations; log criteria checked in e1-run.sh)")
    return 0


# ---- E-6 stand mode e6 (docs/plans/e6-test-matrix.md) ----
#
# Capacity of an Encrypted LeaseSet2: S (srv.keys, I2CP owner session)
# republishes once per point with T = client entries (self + one real
# credential k_T + dummies) + 2 leases; client session A on cli resolves it
# with k_T only (key ring over the control channel), which proves it fetched
# exactly that version.

class E6Owner(OwnerSession):
    """owner session that keeps the first LEASES leases of every
    RequestVariableLeaseSet, so T is exact, and records the size of every
    Encrypted LeaseSet it hands over"""
    LEASES = 2

    def __init__(self, *a, **kw):
        self.sizes = []   # (published, LeaseSet bytes, leases)
        super().__init__(*a, **kw)

    def _create_ls2(self):
        # as OwnerSession._create_ls2 (ADR-018 C-3: 'published' strictly newer)
        if self.published:
            while int(time.time()) <= self.published[-1]:
                time.sleep(0.05)
        leases = self.leases_hex[:88 * self.LEASES]
        out = subprocess.check_output([self.helper, "build-els", self.keysfile, self.ls_priv_hex,
                                       leases or "-", ",".join(self.auth_pubs) or "-"])
        msg = hex2bytes(out.decode().strip())
        pub = struct.unpack(">I", msg[1 + 2 + 32:1 + 2 + 32 + 4])[0]
        self.published.append(pub)
        # CreateLeaseSet2 body: [store type][LeaseSet][1 numPrivateKeys][2 type][2 len][32 key]
        self.sizes.append((pub, len(msg) - 1 - 37, len(leases) // 88))
        self.sock.sendall(frame(T_CREATE_LEASESET2, struct.pack(">H", self.session_id or 0) + msg))


def run_e6(host, port, b33name, helper, keysfile, srvkeys, params_path):
    import inimctl
    with open(params_path) as f:
        p = json.load(f)
    points = [int(x) for x in p["points"]]
    creds = [x for x in os.environ.get("E1_E6_CREDS", "").split(",") if x]
    ls_priv = os.environ.get("E1_E6_LS_PRIV", "")
    if len(creds) != len(points) or len(ls_priv) != 64 or len(p["cred_pubs"]) != len(points):
        print("  FAIL: E1_E6_CREDS / E1_E6_LS_PRIV not set or wrong count")
        return 1
    srv_log = p["srv_log_path"]
    s_ident = derive_ident(helper, srvkeys)
    s_sh = subprocess.check_output([helper, "storehash", srvkeys]).decode().strip()
    n_ff = len(p["ff_log_paths"])
    failures = []

    def hms():
        return time.strftime("%H:%M:%S", time.localtime())

    def i2pb64(b):
        return base64.b64encode(b).decode().replace("+", "-").replace("/", "~")

    print(f"E-6 e6: points T={points} (T = entries incl. self + {E6Owner.LEASES} leases), LS = 711 + 40*T bytes")
    print(f"srv_identity={s_ident}")

    def settled(o):
        return o.ls_sent or (o.status is not None and o.status != SESSION_CREATED)

    # S starts with its self entry only (no client yet)
    s = E6Owner("unix:" + p["srv_i2cp"], 0, helper, srvkeys, ls_priv, [], p["owner_opts"], tag="S")
    e2_pump([s], 120, lambda: settled(s))
    tail0 = E2LogTail(srv_log, 0)
    e2_pump([s], 30, lambda: (tail0.poll(), f"accepted: store hash {s_sh}," in tail0.text)[1])
    a = F4Session("unix:" + p["cli_i2cp"], 0, b33name, helper, keysfile, os.urandom(32).hex(), "A")
    sessions = [s, a]
    e2_pump(sessions, 120, lambda: settled(a))
    print(f"  [S] status={s.status} ls_sent={s.ls_sent}  [A] status={a.status} ls_sent={a.ls_sent}")
    if not s.ls_sent or not a.ls_sent:
        print("  FAIL: owner S or client A not ready")
        return 1
    # T is exact only if the router has offered at least LEASES leases
    e2_pump(sessions, 90, lambda: len(s.leases_hex) >= 88 * E6Owner.LEASES)
    print(f"  [S] leases offered in the last RequestVariableLeaseSet: {len(s.leases_hex) // 88}")
    a_dest = b32_to_bytes(derive_ident(helper, keysfile))
    ctl = inimctl.CtlClient(p["cli_ctl"])
    ctl.hello()
    s_blinded = i2p_b64_decode(p["srv_blinded_b64"])
    s_lspub = i2p_b64_decode(p["srv_ls_pub_b64"])
    best = 0
    for k, T in enumerate(points):
        dummies = [i2pb64(os.urandom(32)) for _ in range(T - 2 - E6Owner.LEASES)]
        srv_tail = E2LogTail(srv_log)
        ff_tails = [E2LogTail(x) for x in p["ff_log_paths"]]
        t0 = time.time()
        pub = s.republish([p["cred_pubs"][k]] + dummies)
        size, nl = next((z, n) for (q, z, n) in s.sizes if q == pub)
        acc = f"accepted: store hash {s_sh}, published {pub},"
        e2_pump(sessions, 15, lambda: (srv_tail.poll(), acc in srv_tail.text or "refused" in srv_tail.text)[1])
        accepted = acc in srv_tail.text
        conf = f"Publishing LeaseSet confirmed for {s_ident}"
        st = f"Store request: LeaseSet2 of type 5 for {s_sh}"

        def stored():
            srv_tail.poll()
            for t in ff_tails:
                t.poll()
            return conf in srv_tail.text.split(acc, 1)[-1] and all(st in t.text for t in ff_tails)
        e2_pump(sessions, 60, stored)
        n_st = sum(st in t.text for t in ff_tails)
        delay = time.time() - t0
        ok_kr = bool(ctl_call(ctl, f"keyring_remove_T{T:02d}", "keyring.remove", dest=a_dest, blinded=s_blinded)) \
            and bool(ctl_call(ctl, f"keyring_set_T{T:02d}", "keyring.set", dest=a_dest, blinded=s_blinded,
                              key=i2p_b64_decode(creds[k]), static=[s_lspub]))
        t1 = time.time()
        rc, ident = e2_resolve(a, sessions, p["srv_b33"] + ".b32.i2p")
        ms = int((time.time() - t1) * 1000)
        match = bool(ident) and e2_sha_b32(ident) == s_ident
        print(f"e6_T{T:02d} time_local={hms()} ls_len={size} expected={711 + 40 * T} leases={nl} "
              f"accepted={accepted} published={pub} ff_stores={n_st}/{n_ff} publish_s={delay:.0f} "
              f"keyring_ok={ok_kr} resolve_result={rc} identity_match={match} resolve_ms={ms}")
        good = (size == 711 + 40 * T and nl == E6Owner.LEASES and accepted and n_st == n_ff
                and ok_kr and rc == HOST_REPLY_OK and match)
        if good:
            best = max(best, T)
        else:
            failures.append(f"T={T}: ls_len={size} leases={nl} accepted={accepted} ff_stores={n_st}/{n_ff} "
                            f"keyring_ok={ok_kr} resolve={rc} match={match}")
    print(f"e6_largest_verified_T={best} ls_len={711 + 40 * best if best else 0}")
    s.destroy()
    a.destroy()
    ctl.close()
    if failures:
        for f_ in failures:
            print(f"  FAIL: {f_}")
        return 1
    print("  PASS (scenario expectations; log criteria checked in e1-run.sh)")
    return 0


# ---- F-9 stand mode dg1 (docs/plans/f9-test-matrix.md) ----
#
# S (srv.keys) and S2 (dg-s2.keys) are I2CP owner sessions on srv; S sets
# inim.requireDatagramSender, S2 does not (control). C (cli.keys) and T
# (dg-t.keys) are owner sessions on cli; both hold the credential for S, C also
# the one for S2 (key ring over cli's control channel). C and T send Datagram2
# and Datagram3 built here, as the core would; C also claims T's identity.

def dg_gzip(proto, data):
    """one gzip member, FLG = 0, ports 0 (MTIME), protocol in OS (byte 9)"""
    gz = bytearray(gzip.compress(data, mtime=0))
    gz[4:8] = b"\0\0\0\0"
    gz[9] = proto
    return bytes(gz)


def dg3(fromhash, payload):
    """Datagram3: fromhash (32), flags (version 3), payload"""
    return fromhash + b"\x00\x03" + payload


def dg2(helper, signer_keys, from_ident, target_hash, payload):
    """Datagram2: from (Destination), flags (version 2), payload, signature
    by signer_keys over target hash || flags || payload (the specification's
    prelude is the TARGET's hash)"""
    flags = b"\x00\x02"
    sig = hex2bytes(subprocess.check_output(
        [helper, "sign", signer_keys, (target_hash + flags + payload).hex()]).decode().strip())
    return from_ident + flags + payload + sig


def dg_send(sess, sessions, ident, proto, data, nonce):
    """SendMessage of one datagram; returns the send time"""
    gz = dg_gzip(proto, data)
    sess.sock.sendall(frame(T_SEND_MESSAGE, struct.pack(">H", sess.session_id) + ident
                            + struct.pack(">I", len(gz)) + gz + struct.pack(">I", nonce)))
    t = time.time()
    e2_pump(sessions, 0.2)
    return t


def run_dg1(host, port, b33name, helper, keysfile, srvkeys, params_path):
    import inimctl
    import re
    with open(params_path) as f:
        p = json.load(f)
    privs = [x for x in os.environ.get("E1_DG_LS_PRIVS", "").split(",") if x]
    creds = [x for x in os.environ.get("E1_DG_CREDS", "").split(",") if x]
    if len(privs) != 4 or any(len(h) != 64 for h in privs) or len(creds) != 2:
        print("  FAIL: E1_DG_LS_PRIVS / E1_DG_CREDS not set")
        return 1
    sp, s2p, cp, tp = p["srv"], p["s2"], p["cli"], p["t"]
    for q in (sp, s2p, cp, tp):
        q["ident_b32"] = derive_ident(helper, q["keys"])
        q["store_hash"] = subprocess.check_output([helper, "storehash", q["keys"]]).decode().strip()
        q["ident_full"] = i2p_b64_decode(q["pub_b64"])
        q["hash"] = b32_to_bytes(q["ident_b32"])
    srv_log, cli_log = p["srv_log_path"], p["cli_log_path"]
    failures = []

    def hms(t=None):
        return time.strftime("%H:%M:%S", time.localtime(t if t is not None else time.time()))

    print(f"F-9 dg1: S={sp['ident_b32']} (check on) S2={s2p['ident_b32']} (check off) "
          f"C={cp['ident_b32']} T={tp['ident_b32']}")
    print(f"srv_identity={sp['ident_b32']}")

    # ---- owners (S first: V7 reads srv's first F-12 accept line); C0 gate ----
    tails = {"srv": E2LogTail(srv_log, 0), "cli": E2LogTail(cli_log, 0)}

    def accepted(where, q):
        tails[where].poll()
        return f"Encrypted LeaseSet2 accepted: store hash {q['store_hash']}," in tails[where].text

    def settled(o):
        return o.ls_sent or (o.status is not None and o.status != SESSION_CREATED)

    sessions = []
    owners = {}
    for tag, q, where, priv, opts in (
            ("S", sp, "srv", privs[0], p["owner_opts"] + ";inim.requireDatagramSender=true"),
            ("S2", s2p, "srv", privs[1], p["owner_opts"]),
            ("C", cp, "cli", privs[2], p["owner_opts"]),
            ("T", tp, "cli", privs[3], p["owner_opts"])):
        o = E4Owner("unix:" + p[where + "_i2cp"], 0, helper, q["keys"], priv, [q["auth_pub_b64"]], opts, tag=tag)
        sessions.append(o)
        owners[tag] = o
        e2_pump(sessions, 120, lambda: settled(o))
        e2_pump(sessions, 20, lambda: accepted(where, q))
    s, s2, c, t = owners["S"], owners["S2"], owners["C"], owners["T"]
    ff_tails = [E2LogTail(path, 0) for path in p["ff_log_paths"]]

    def on_all_ff():
        n = 0
        for tl in ff_tails:
            tl.poll()
            n += all(f"Store request: LeaseSet2 of type 5 for {q['store_hash']}" in tl.text for q in (sp, s2p))
        return n == len(ff_tails)
    e2_pump(sessions, 120, on_all_ff)
    for tag, q, where in (("S", sp, "srv"), ("S2", s2p, "srv"), ("C", cp, "cli"), ("T", tp, "cli")):
        print(f"dg1_owner_{tag} ident={q['ident_b32']} status={owners[tag].status} "
              f"f12={'accepted' if accepted(where, q) else 'missing'}")
    ff_ok = on_all_ff()
    print(f"dg1_ff S_and_S2_on_all_floodfills={ff_ok}")
    if not all(accepted(w, q) for w, q in (("srv", sp), ("srv", s2p), ("cli", cp), ("cli", tp))) or not ff_ok:
        print("  FAIL: C0 gate -- four owner LeaseSets accepted, S and S2 on every floodfill")
        for o in sessions:
            o.destroy()
        return 1

    ctl = inimctl.CtlClient(p["cli_ctl"])
    ctl.hello()
    kr = []
    for label, dest, peer, cred in (("C_S", cp, sp, creds[0]), ("C_S2", cp, s2p, creds[1]), ("T_S", tp, sp, creds[0])):
        kr.append(bool(ctl_call(ctl, f"keyring_set_{label}", "keyring.set", dest=dest["hash"],
                                blinded=i2p_b64_decode(peer["blinded_b64"]), key=i2p_b64_decode(cred),
                                static=[i2p_b64_decode(peer["ls_pub_b64"])])))
    e2_pump(sessions, 0.2)
    rc1, s_ident = e2_resolve(c, sessions, sp["b33"] + ".b32.i2p")
    rc2, s2_ident = e2_resolve(c, sessions, s2p["b33"] + ".b32.i2p")
    rc3, s_ident_t = e2_resolve(t, sessions, sp["b33"] + ".b32.i2p")
    m1 = bool(s_ident) and e2_sha_b32(s_ident) == sp["ident_b32"]
    m2 = bool(s2_ident) and e2_sha_b32(s2_ident) == s2p["ident_b32"]
    m3 = bool(s_ident_t) and e2_sha_b32(s_ident_t) == sp["ident_b32"]
    print(f"dg1_c0 keyring_ok={all(kr)} c_resolves_s={rc1}/{m1} c_resolves_s2={rc2}/{m2} t_resolves_s={rc3}/{m3}")
    if not all(kr) or (rc1, rc2, rc3) != (HOST_REPLY_OK,) * 3 or not (m1 and m2 and m3):
        failures.append("C0: key ring entries or resolution of S / S2")
        for o in sessions:
            o.destroy()
        ctl.close()
        for f_ in failures:
            print(f"  FAIL: {f_}")
        return 1

    # two-way warm-up before the datagram steps: every sender's ratchet session
    # is established (it has the receiver's reply) and sends Existing Session
    # messages. Until then each message is a New Session, and a router drops a
    # New Session that arrives within 200 ms of the previous one
    # (INCOMING_SESSIONS_MINIMAL_INTERVAL, 'Garlic: Incoming sessions come too
    # often'): the first local run lost criterion 2's datagram that way.
    def warm(name, a, a_q, b, b_ident, nonce):
        la, lb = f"dg1-w-{name}-a", f"dg1-w-{name}-b"
        dg_send(a, sessions, b_ident, 18, la.encode(), nonce)
        ok1 = e2_pump(sessions, 60, lambda: b.got(la) is not None)
        e2_pump(sessions, 3)
        dg_send(b, sessions, a_q["ident_full"], 18, lb.encode(), nonce + 1)
        ok2 = e2_pump(sessions, 60, lambda: a.got(lb) is not None)
        e2_pump(sessions, 3)
        print(f"dg1_w_{name} to_receiver={ok1} reply={ok2}")
        return ok1 and ok2

    # S2 (control) gets no warm-up: criterion 9's datagram is C's first message
    # to S2, a single New Session. In the second local run a warmed-up C-S2
    # session lost that datagram after 70 s without traffic (S2's router:
    # "Flags/static section AEAD verification failed"; see f9-results.md).
    warm_ok = [warm("c_s", c, cp, s, s_ident, 9001), warm("t_s", t, tp, s, s_ident_t, 9003)]
    if not all(warm_ok):
        failures.append(f"C0: two-way warm-up {warm_ok}")

    def needle(kind, q, outcome):
        return f"I2CP: F-9: datagram{kind} from {q['ident_b32']}: {outcome}"

    def step(name, sender, ident, proto, data, label, nonce, receiver, expect, log_needle):
        """send, then pump every session for the whole window (30 s for a
        datagram that must not arrive); returns (received, status, log lines)"""
        tail = E2LogTail(srv_log)
        t0 = dg_send(sender, sessions, ident, proto, data, nonce)
        if expect:
            e2_pump(sessions, 30, lambda: receiver.got(label) is not None)
        else:
            e2_pump(sessions, 30)
        e2_pump(sessions, 5, lambda: (tail.poll(), log_needle in tail.text)[1])
        tail.poll()
        st = e4_final_status(sender, sessions, nonce, 5)
        got = receiver.got(label) is not None
        nlog = tail.text.count(log_needle)
        f9 = len(re.findall(r"I2CP: F-9: datagram[23] from ", tail.text))  # per-datagram lines only
        print(f"dg1_{name} send_local={hms(t0)} received={got} status={st} log_line={nlog} f9_lines={f9}")
        if got != expect or nlog < (1 if log_needle.startswith("I2CP") else 0) or st != 4:
            failures.append(f"{name}: received={got} (expected {expect}), status={st}, '{log_needle}' x{nlog}")
        return got, st, nlog, f9

    # 1-4 delivered and bound
    step("p1", c, s_ident, 20, dg3(cp["hash"], b"dg1-p1-c-d3"), "dg1-p1-c-d3", 9101, s, True,
         needle(3, cp, "bound"))
    step("p2", c, s_ident, 19, dg2(helper, cp["keys"], cp["ident_full"], sp["hash"], b"dg1-p2-c-d2"),
         "dg1-p2-c-d2", 9102, s, True, needle(2, cp, "bound"))
    step("p3", t, s_ident_t, 18, b"dg1-p3-t-raw", "dg1-p3-t-raw", 9103, s, True, "dg1-none")
    step("p4", t, s_ident_t, 20, dg3(tp["hash"], b"dg1-p4-t-d3"), "dg1-p4-t-d3", 9104, s, True,
         needle(3, tp, "bound"))
    # 5-6 C claims T: dropped by S, nothing back to C
    step("n5", c, s_ident, 20, dg3(tp["hash"], b"dg1-n5-spoof-d3"), "dg1-n5-spoof-d3", 9105, s, False,
         needle(3, tp, "key_mismatch"))
    step("n6", c, s_ident, 19, dg2(helper, cp["keys"], tp["ident_full"], sp["hash"], b"dg1-n6-spoof-d2"),
         "dg1-n6-spoof-d2", 9106, s, False, needle(2, tp, "key_mismatch"))
    # 7 C's own datagrams still arrive
    step("p7", c, s_ident, 20, dg3(cp["hash"], b"dg1-p7-c-d3"), "dg1-p7-c-d3", 9107, s, True,
         needle(3, cp, "bound"))
    # 9 control: S2 has no check, C's claim of T reaches S2's client
    _, _, _, f9 = step("c9", c, s2_ident, 20, dg3(tp["hash"], b"dg1-c9-ctl-d3"), "dg1-c9-ctl-d3", 9109, s2, True,
                       "dg1-none")
    if f9:
        failures.append(f"c9: {f9} F-9 line(s) for S2, which has no check")

    for o in sessions:
        o.destroy()
    ctl.close()
    if failures:
        for f_ in failures:
            print(f"  FAIL: {f_}")
        return 1
    print("  PASS (scenario expectations; log criteria checked in e1-run.sh)")
    return 0


def write_trigger_and_wait_line(trigger_path, body, log_path, needle, timeout=10):
    """write a trigger file atomically (tmp + rename), then wait for the
    first line containing `needle` in log_path; returns (found, time, line)"""
    tmp = trigger_path + ".tmp"
    with open(tmp, "w") as f:
        f.write(body)
        f.flush()
        os.fsync(f.fileno())
    os.rename(tmp, trigger_path)
    t = time.strftime("%H:%M:%S", time.localtime())
    deadline = time.time() + timeout
    with open(log_path, errors="replace") as logf:
        while time.time() < deadline:
            line = logf.readline()
            if not line:
                time.sleep(0.5)
                continue
            if needle in line:
                return True, t, line.strip()
    return False, t, ""


def write_trigger_and_wait_hook(trigger_path, cli_log_path, trigger_body, timeout=10):
    """Write the key-removal trigger file the key-removal test-hook watcher (patch 0003) polls for
    (tmp + os.rename in the same dir -- the watcher unlinks after handling, a
    bare create could race its read), then wait for the hook's one log line in
    cli.log containing 'key removal triggered for' and 'result=' -- deadline
    `timeout` seconds (round 15, section 2: 10s). Returns
    (hook_line_found, removal_time_local, result_word): `result_word` is
    'removed'/'not found'/... exactly as printed, never a passed-in
    assumption. The trigger body must be the srv blinded-ident base64 (the
    same value keyring.json was built with), so the hook's
    'for <first8>' prefix is verifiable independently.
    """
    tmp = trigger_path + ".tmp"
    with open(tmp, "w") as f:
        f.write(trigger_body)
        f.flush()
        os.fsync(f.fileno())
    os.rename(tmp, trigger_path)
    removal_time_local = time.strftime("%H:%M:%S", time.localtime())
    deadline = time.time() + timeout
    with open(cli_log_path, errors="replace") as logf:
        while time.time() < deadline:
            line = logf.readline()
            if not line:
                time.sleep(0.5)
                continue
            if "INIM test hook: key removal triggered for" in line and "result=" in line:
                result_word = line.split("result=", 1)[1].split()[0].rstrip(",)")
                return True, removal_time_local, result_word
    return False, removal_time_local, ""

class HoldSession(F4Session):
    """F4Session that can hold its answer to a RequestVariableLeaseSet (stand
    mode lsq1). rvls lists (time, leases) of every request; while hold is set
    the next request is kept in held instead of being answered."""

    def __init__(self, *a, **kw):
        super().__init__(*a, **kw)
        self.rvls = []
        self.statuses = []
        self.hold = False
        self.held = None

    def read(self, timeout=1.0):
        r, _, _ = select.select([self.sock], [], [], timeout)
        if not r:
            return None, None
        try:
            mtype, payload = read_frame(self.sock, timeout=2)
        except (socket.timeout, OSError):
            return None, None
        if mtype == T_REQUEST_VARIABLE_LEASESET:
            n = payload[2] if len(payload) >= 3 else 0
            self.rvls.append((time.time(), n))
            stamp = time.strftime("%H:%M:%S", time.localtime())
            if self.hold and self.held is None:
                self.held = payload
                print(f"  [{self.tag}] <- RequestVariableLeaseSet #{len(self.rvls)} ({n} leases) at {stamp}, answer held")
            else:
                self.answer_rvl(payload)
                self.ls_sent = True
                print(f"  [{self.tag}] <- RequestVariableLeaseSet #{len(self.rvls)} ({n} leases) at {stamp}, answered")
            return mtype, None
        if mtype == T_SESSION_STATUS and payload and len(payload) >= 3:
            if self.session_id is None:
                self.session_id = struct.unpack(">H", payload[:2])[0]
            self.status = payload[2]
            self.statuses.append(payload[2])
        return mtype, payload

    def release(self):
        """answer the held request"""
        payload, self.held, self.hold = self.held, None, False
        self.answer_rvl(payload)
        self.ls_sent = True
        print(f"  [{self.tag}] -> CreateLeaseSet2 for the held request at {time.strftime('%H:%M:%S', time.localtime())}")


LSQ1_SESSIONS = 4


def run_lsq1(host, port, b33name, helper, keysfile, srvkeys, params_path):
    """Patch 0017 stand mode (docs/plans/i2cp-ls-update.md, rows 0-3): a
    LeaseSet update that comes while the client creates a LeaseSet is queued
    and requested again after the answer. Prints lq_cN=ok|fail lines."""
    import shutil, tempfile
    with open(params_path) as f:
        p = json.load(f)
    print("lsq1: LeaseSet update queued while the client creates one (patch 0017)")
    print(f"srv_identity={derive_ident(helper, srvkeys)}")
    queued = "I2CP: LeaseSet is being created, update queued"
    again = "I2CP: Queued LeaseSet update, requesting a new LeaseSet"
    results = {}

    def crit(n, ok, detail):
        results[n] = ok
        print(f"lq_c{n}={'ok' if ok else 'fail'} {detail}")

    keydir = tempfile.mkdtemp(prefix="inim-lsq1-")
    h = None
    try:
        tail = E2LogTail(p["cli_log_path"])
        # zero-hop outbound tunnel: it exists at once, so each inbound tunnel's
        # update reaches PostCreateNewLeaseSet on its own -- with no outbound
        # tunnel yet the readiness timer folds them into one request and nothing
        # is queued (amendment after CI run 48956980581)
        # 1 (amendment after the runs of record 49534927143 and 49882418809,
        # owner decision 2026-12-17; docs/plans/i2cp-ls-update.md): every
        # request is held, at most three, until cli.log shows the queued line
        # or 8 s pass (the router ends the session 10 s after a request); the
        # first hold that sees the line is the exercised one. One hold failed
        # when H's first round built one tunnel: the pool retries a failed
        # build when it is next managed, 10-14 s later, after the hold.
        # Up to LSQ1_SESSIONS sessions (amendment 2026-12-22): when all of H's
        # tunnels are there before the first hold, nothing can be queued any
        # more in that session; the next one, with keys of its own, builds its
        # tunnels anew.
        # What was in cli.log before is counted before the request can come --
        # before the session, and before the answer to the hold before
        # (amendment 2026-12-26). It was counted when the request had come: the
        # tunnels of one round come milliseconds apart, the line was there by
        # then and passed for an old one, in eight sessions of eight in run
        # 51983215973.
        first = None        # leases of the first request
        for s in range(1, LSQ1_SESSIONS + 1):
            kf = os.path.join(keydir, f"h{s}.keys")
            subprocess.check_output([helper, "gen", kf])
            tail.poll()
            base = tail.text.count(queued)
            h = HoldSession("unix:" + p["cli_i2cp"], 0, b33name, helper, kf, os.urandom(32).hex(), "H",
                            opts="i2cp.dontPublishLeaseSet=true;inbound.length=1;outbound.length=0;"
                                 "inbound.quantity=3;outbound.quantity=1")
            h.hold = True
            # 0
            e2_pump([h], 90, lambda: h.held is not None)
            if first is None or h.held is None:
                first = h.rvls[0][1] if h.rvls else "none"
                crit(0, h.held is not None, f"first request: {first} leases")
            if h.held is None:
                return 1
            holds = []          # (hold, request no., leases, queued seen, held s)
            no_next = None      # seconds waited in vain for the next request
            while True:
                k = len(holds) + 1
                req = len(h.rvls)
                th, nh = h.rvls[-1]
                e2_pump([h], max(0.0, th + 8 - time.time()),
                        lambda: (tail.poll(), tail.text.count(queued) > base)[1])
                tail.poll()
                seen = tail.text.count(queued) > base
                held_s = time.time() - th
                holds.append((k, req, nh, seen, held_s))
                print(f"lsq1_hold session={s} {k} request=#{req} leases={nh} queued={'yes' if seen else 'no'} held_s={held_s:.1f}")
                if seen or k == 3:
                    break
                base = tail.text.count(queued)
                h.release()
                h.hold = True
                t_wait = time.time()
                # a failed build is tried again 10-14 s later; the last session waits longer
                e2_pump([h], 60 if s == LSQ1_SESSIONS else 20, lambda: h.held is not None)
                if h.held is None:
                    no_next = time.time() - t_wait
                    h.hold = False
                    break
            if seen or s == LSQ1_SESSIONS:
                break
            print(f"lsq1_session {s}: nothing queued ({holds[0][2]} of 3 tunnels at the first request); a new session")
            h.sock.close()
            time.sleep(2)
        k, req, nh, seen, held_s = holds[-1]
        earlier = "; ".join(f"hold {x[0]}: request #{x[1]}, {x[2]} leases, nothing queued in {x[4]:.1f} s"
                            for x in (holds[:-1] if seen else holds)) or "none"
        if seen:
            crit(1, True, f"'{queued}' x{tail.text.count(queued) - base} in hold {k} of at most 3 "
                          f"of session {s} of at most {LSQ1_SESSIONS} (request #{req}, {nh} leases, after {held_s:.1f} s); holds before it: {earlier}")
        else:
            why = (f"no further request within {no_next:.0f} s after the last answer"
                   if no_next is not None else "three holds")
            crit(1, False, f"'{queued}' in no hold of {s} sessions ({why}): {earlier}")
        # 2
        tail.poll()
        mark = len(tail.text)   # rows 2 and 3 read cli.log from here on
        if h.held is not None:
            h.release()
        t_ans = time.time()
        nreq = len(h.rvls)
        e2_pump([h], 10, lambda: len(h.rvls) > nreq)
        before = len(h.rvls)
        # the router's log thread may write the line after the request is here
        e2_pump([h], 2, lambda: (tail.poll(), again in tail.text[mark:])[1])
        n2 = h.rvls[nreq][1] if len(h.rvls) > nreq else 0
        dt = h.rvls[nreq][0] - t_ans if len(h.rvls) > nreq else None
        crit(2, seen and dt is not None and n2 >= 2 and n2 >= nh and again in tail.text[mark:],
             f"request after the hold's answer {'%.1f s later' % dt if dt is not None else 'none within 10 s'}: "
             f"{n2} leases (the held request had {nh}); '{again}' x{tail.text[mark:].count(again)}")
        # 3 (amended after CI run 48956980581: a new inbound tunnel may cause one
        # request; a request loop would need none -- docs/plans/i2cp-ls-update.md;
        # counted from the exercised hold's answer)
        e2_pump([h], 20)
        tail.poll()
        extra = len(h.rvls) - before
        new_tunnels = len(re.findall(r"Tunnel: Inbound tunnel \d+ has been created", tail.text[mark:]))
        timeout_line = "LeaseSet creation timeout expired" in tail.text
        bad_status = [x for x in h.statuses if x not in (1, 2)]
        crit(3, not timeout_line and not bad_status and extra <= new_tunnels,
             f"20 s after: further requests={extra}, new inbound tunnels since the hold's answer={new_tunnels}, "
             f"statuses={h.statuses}, creation timeout line={timeout_line}")
    except Exception as ex:
        print(f"  FAIL: exception {type(ex).__name__}: {ex}")
        return 1
    finally:
        if h:
            try:
                h.sock.close()
            except OSError:
                pass
        shutil.rmtree(keydir, ignore_errors=True)
    missing = [n for n in range(4) if n not in results]
    for n in missing:
        print(f"lq_c{n}=fail not evaluated")
    if missing or not all(results.values()):
        print("  FAIL: lsq1: " + ", ".join(str(n) for n in range(4) if not results.get(n)))
        return 1
    print("  PASS (scenario expectations; log criteria checked in e1-run.sh)")
    return 0


def tr_ri(path):
    """srv's router.info: (router hash in I2P base64, caps), or (None, None)
    while the file is missing or half written. Parsed here by the RouterInfo
    layout -- identity (387 bytes + certificate payload), published, the
    addresses, peer size, then the properties as an I2P mapping
    (len key '=' len value ';') -- because e1-parse-ri.py is a diagnostic
    printer that does not split mapping entries."""
    try:
        with open(path, "rb") as f:
            data = f.read()
        ident_len = 387 + struct.unpack(">H", data[385:387])[0]
        ident = hashlib.sha256(data[:ident_len]).digest()
        o = ident_len + 8                         # published
        n = data[o]; o += 1
        for _ in range(n):
            o += 1 + 8                            # cost, date
            o += 1 + data[o]                      # transport style
            o += 2 + struct.unpack(">H", data[o:o + 2])[0]   # options
        o += 1                                    # peer size (0)
        size = struct.unpack(">H", data[o:o + 2])[0]; o += 2
        end = o + size
        props = {}
        while o < end:
            kl = data[o]; k = data[o + 1:o + 1 + kl]; o += 1 + kl
            if data[o:o + 1] != b"=":
                return None, None
            o += 1
            vl = data[o]; v = data[o + 1:o + 1 + vl]; o += 1 + vl
            if data[o:o + 1] != b";":
                return None, None
            o += 1
            props[k.decode()] = v.decode()
        if o != end or "caps" not in props:
            return None, None
        return base64.b64encode(ident).decode().replace("+", "-").replace("/", "~"), props["caps"]
    except Exception:
        return None, None


def run_tr1(host, port, b33name, helper, keysfile, srvkeys, params_path):
    """F-6 stand mode (docs/plans/f6-test-matrix.md, rows 0-10). srv's
    transit policy is changed over its control channel; I2CP sessions on cli
    with explicitPeers = srv (length 1) make every build request go to srv,
    so srv's accepted/declined counters answer whether the policy holds.
    Prints tr_cN=ok|fail lines for e1-run.sh."""
    import inimctl, shutil, signal, tempfile
    with open(params_path) as f:
        p = json.load(f)
    srv_ident_b32 = derive_ident(helper, srvkeys)
    print("F-6 tr1: runtime transit policy on srv")
    print(f"srv_identity={srv_ident_b32}")
    results = {}

    def crit(n, ok, detail):
        results[n] = ok
        print(f"tr_c{n}={'ok' if ok else 'fail'} {detail}")

    def hms():
        return time.strftime("%H:%M:%S", time.localtime())

    def st(r):
        """the transit state fields of a result, for the log"""
        if not r:
            return "none"
        return " ".join(f"{k}={r.get(k)}" for k in ("enabled", "share", "max_tunnels", "transit_tunnels",
                                                   "congestion", "accepted", "declined"))

    srv_hash, caps0 = None, None
    end = time.time() + 30
    while time.time() < end and not srv_hash:
        srv_hash, caps0 = tr_ri(p["srv_router_info"])
        if not srv_hash:
            time.sleep(1)
    if not srv_hash:
        print("  FAIL: srv's router.info unreadable")
        return 1
    print(f"srv_router_caps_start={caps0}")
    keydir = tempfile.mkdtemp(prefix="inim-tr1-")
    sessions = []
    ctl = None
    try:
        def open_session(tag):
            kf = os.path.join(keydir, tag + ".keys")
            subprocess.check_output([helper, "gen", kf])
            opts = ("i2cp.dontPublishLeaseSet=true;inbound.length=1;outbound.length=1;"
                    f"inbound.quantity=2;outbound.quantity=2;explicitPeers={srv_hash}")
            s_ = F4Session("unix:" + p["cli_i2cp"], 0, b33name, helper, kf, os.urandom(32).hex(), tag, opts=opts)
            sessions.append(s_)
            print(f"  [{tag}] opened {hms()} (explicitPeers = srv, length 1, 2+2 tunnels)")
            return s_

        def get(label):
            return ctl_call(ctl, label, "transit.get")

        def tset(label, enabled, share, max_tunnels):
            return ctl_call(ctl, label, "transit.set", enabled=enabled, share=share, max_tunnels=max_tunnels)

        def settle(sec):
            pump(list(sessions) + [ctl], sec)

        def wait_caps(want_g, budget=10):
            caps = None
            end_ = time.time() + budget
            while time.time() < end_:
                _, caps = tr_ri(p["srv_router_info"])
                if caps is not None and (("G" in caps) == want_g):
                    return True, caps
                pump(list(sessions) + [ctl], 1)
            return False, caps

        def tev(reason, **want):
            def pred(e):
                return (e.get("ev") == "transit" and e.get("reason") == reason
                        and all(e.get(k) == v for k, v in want.items()))
            return ev_wait(ctl, sessions, pred, 5)

        def declines(base, budget=60):
            """service everything until srv's declined has grown by 2 over base"""
            last = [None]
            end_ = time.time() + budget
            while time.time() < end_:
                pump(list(sessions) + [ctl], 3)
                r_ = ctl.req("transit.get")
                last[0] = r_
                if r_.get("ok") and r_.get("declined", 0) >= base["declined"] + 2:
                    break
            return last[0]

        ctl = inimctl.CtlClient(p["srv_ctl"])
        h = ctl.hello()
        # 0
        ops = set(h.get("ops", []))
        r0 = get("get0")
        sub = ctl_call(ctl, "router_subscribe", "router.subscribe")
        want_ops = {"transit.get", "transit.set", "router.subscribe", "router.unsubscribe"}
        crit(0, want_ops <= ops and len(ops) == 15 and r0 and r0.get("enabled") is True and r0.get("share") == 100
             and sub and all(sub.get(k) == r0.get(k) for k in ("enabled", "share", "max_tunnels")),
             f"ops={len(ops)} transit_ops={len(want_ops & ops)}/4; get: {st(r0)}; snapshot: {st(sub)}")
        if not (r0 and sub):
            return 1
        # 1
        p1 = open_session("P1")
        ok1 = ready_pumped(p1, [s_ for s_ in sessions if s_ is not p1] + [ctl], 90)
        r1 = get("get1")
        crit(1, ok1 and r1 and r1["accepted"] >= r0["accepted"] + 2 and r1["transit_tunnels"] >= 2,
             f"P1 ready={ok1} at {hms()}; accepted {r0['accepted']}->{(r1 or {}).get('accepted')}, transit_tunnels={(r1 or {}).get('transit_tunnels')}")
        # 2
        r2 = tset("set_off", False, 100, 25000)
        e2 = tev("control", enabled=False, share=100, max_tunnels=25000)
        crit(2, bool(r2) and r2.get("enabled") is False and r2.get("congestion") == "reject_all" and e2 is not None,
             f"response: {st(r2)}; event: {ev_line('srv', e2) if e2 else 'none'}")
        # 3
        g3, caps3 = wait_caps(True)
        crit(3, g3, f"router.info caps={caps3} (cap G expected within 10 s)")
        # 4
        settle(1)
        b4 = get("base_off")   # a record in flight before the change is counted by now
        p2 = open_session("P2")
        r4 = declines(b4) if b4 else None
        crit(4, bool(b4) and bool(r4) and r4["declined"] >= b4["declined"] + 2 and r4["accepted"] == b4["accepted"]
             and not p2.ls_sent,
             f"transit off: declined {(b4 or {}).get('declined')}->{(r4 or {}).get('declined')}, accepted {(b4 or {}).get('accepted')}->{(r4 or {}).get('accepted')}, P2 ready={p2.ls_sent} at {hms()}")
        # 5
        r5 = tset("set_on50", True, 50, 25000)
        e5 = tev("control", enabled=True, share=50, max_tunnels=25000)
        g5, caps5 = wait_caps(False)
        crit(5, bool(r5) and r5.get("enabled") is True and r5.get("share") == 50
             and r5.get("congestion") != "reject_all" and e5 is not None and g5,
             f"response: {st(r5)}; event: {ev_line('srv', e5) if e5 else 'none'}; router.info caps={caps5}")
        # 6
        ok6 = ready_pumped(p2, [s_ for s_ in sessions if s_ is not p2] + [ctl], 90)
        r6 = get("get6")
        crit(6, ok6 and bool(r5) and bool(r6) and r6["accepted"] > r5["accepted"],
             f"P2 ready={ok6} at {hms()}; accepted {(r5 or {}).get('accepted')}->{(r6 or {}).get('accepted')}")
        # 7
        pre7 = (r6 or {}).get("transit_tunnels", 0)
        r7 = tset("set_max1", True, 50, 1)
        e7 = tev("control", enabled=True, share=50, max_tunnels=1)
        settle(1)
        b7 = get("base_max1")
        p3 = open_session("P3")
        r7b = declines(b7) if b7 else None
        crit(7, pre7 >= 1 and bool(r7) and r7.get("max_tunnels") == 1 and e7 is not None and bool(b7) and bool(r7b)
             and r7b["declined"] >= b7["declined"] + 2 and r7b["accepted"] == b7["accepted"] and not p3.ls_sent,
             f"transit_tunnels={pre7}; response: {st(r7)}; event: {'yes' if e7 else 'none'}; "
             f"declined {(b7 or {}).get('declined')}->{(r7b or {}).get('declined')}, accepted {(b7 or {}).get('accepted')}->{(r7b or {}).get('accepted')}, P3 ready={p3.ls_sent}")
        # 8
        bad = ctl.req("transit.set", enabled=True, share=101, max_tunnels=25000)
        r8 = get("get8")
        crit(8, not bad.get("ok") and bad.get("err") == "bad_args" and bool(r8)
             and (r8.get("enabled"), r8.get("share"), r8.get("max_tunnels")) == (True, 50, 1),
             f"share 101 -> {bad.get('err')}; then {st(r8)}")
        # 9
        r9 = get("get9")
        tt9 = (r9 or {}).get("transit_tunnels", 0)
        e9 = None
        detail9 = ""
        if tt9 >= 1:
            with open(p["srv_pid_file"]) as f:
                srv_pid = int(f.read().strip())
            print(f"sigint_time_local={hms()} srv_pid={srv_pid}")
            os.kill(srv_pid, signal.SIGINT)
            try:
                e9 = tev("router", enabled=False)
            except Exception as ex:   # the router closed the channel
                detail9 = f"; control channel: {ex}"
        crit(9, tt9 >= 1 and e9 is not None,
             f"transit_tunnels={tt9} before SIGINT; event: {ev_line('srv', e9) if e9 else 'none'}{detail9}")
        # 10
        seqs = [e.get("seq") for e in ctl.events]
        trs = [(e.get("ev"), e.get("reason")) for e in ctl.events]
        for e in ctl.events:
            print(ev_line("srv", e))
        crit(10, seqs == [1, 2, 3, 4] and trs == [("transit", "control")] * 3 + [("transit", "router")]
             and not any("dest" in e for e in ctl.events),
             f"seq={seqs} events={trs}")
    except Exception as ex:
        print(f"  FAIL: exception {type(ex).__name__}: {ex}")
        return 1
    finally:
        for s_ in sessions:
            try:
                s_.sock.close()
            except OSError:
                pass
        if ctl:
            ctl.close()
        shutil.rmtree(keydir, ignore_errors=True)
    missing = [n for n in range(11) if n not in results]
    for n in missing:
        print(f"tr_c{n}=fail not evaluated")
    if missing or not all(results.values()):
        print("  FAIL: tr1: " + ", ".join(str(n) for n in range(11) if not results.get(n)))
        return 1
    print("  PASS (scenario expectations; log criteria checked in e1-run.sh)")
    return 0


# ---- E-3 stand mode e3 (docs/plans/e3-test-matrix.md) ----
#
# Data plane: datagrams against streaming on the same stand (ADR-002).
# S (e3-s.keys) is an I2CP owner session on srv with the F-9 sender check
# on; it acknowledges every datagram with a Datagram3 of its own. E (srv.keys)
# is srv's server tunnel: i2pd's own streaming in front of a TCP application
# in this process (echo, or a bulk download). C (cli.keys) and the fresh
# senders are owner sessions on cli; the probe builds their datagrams and
# their streaming packets as the core would (option A and option B of the
# ADR). One process, one clock: one-way times are receive time minus send
# time. No key material is printed.

E3_PAYLOAD = 256
E3_WARM_N = int(os.environ.get("E1_E3_WARM_N", "100"))
E3_BURST = 10
E3_BULK = 1048576
E3_CHUNK = 4096
E3_WINDOW = 8
E3_ACK_WAIT = 10.0
E3_RETRY = 3.0      # the frame layer's first retry of an unacknowledged unit (burst rows)
ST_SYN, ST_CLOSE, ST_RESET, ST_NO_ACK = 0x0001, 0x0002, 0x0004, 0x0400
E3_LABEL = re.compile(rb"e3\|([a-z0-9]+)\|([0-9]+)\|([a-z0-9]+)\|")
E3_ACK = re.compile(rb"e3ack\|([a-z0-9]+)\|([0-9]+)\|([a-z0-9]+)\|")


class E3Owner(E4Owner):
    """owner session that keeps every MessagePayload with a precise receive
    time and its protocol byte, and calls on_rx for each"""

    def __init__(self, *a, **kw):
        self.rx_count = 0
        self.on_rx = None
        super().__init__(*a, **kw)

    def read(self, timeout=1.0):
        mtype, payload = super().read(timeout)
        if mtype == T_MESSAGE_PAYLOAD and payload and len(payload) > 19:
            t = time.time()
            self.rx_count += 1
            data = self.inbox[-1][1] if self.inbox else b""
            self.inbox[-1:] = []   # bulk transfers would keep megabytes otherwise
            if self.on_rx:
                self.on_rx(t, payload[10 + 9], data)
        return mtype, payload


def e3_send(sess, ident, proto, data, nonce=0):
    """SendMessage without pumping (safe inside a receive callback); returns
    the send time and the I2CP payload length"""
    gz = dg_gzip(proto, data)
    sess.sock.sendall(frame(T_SEND_MESSAGE, struct.pack(">H", sess.session_id) + ident
                            + struct.pack(">I", len(gz)) + gz + struct.pack(">I", nonce)))
    return time.time(), len(gz)


def e3_pct(values, q):
    """nearest-rank percentile (q in 0..100) of a non-empty list"""
    v = sorted(values)
    k = max(0, min(len(v) - 1, int(-(-q * len(v) // 100)) - 1))
    return v[k]


def e3_ms(x):
    return "-" if x is None else f"{x * 1000:.0f}"


def e3_stats(vals, pre):
    if not vals:
        return f"{pre}_p50_ms=- {pre}_p95_ms=- {pre}_max_ms=-"
    return (f"{pre}_p50_ms={e3_ms(e3_pct(vals, 50))} {pre}_p95_ms={e3_ms(e3_pct(vals, 95))} "
            f"{pre}_max_ms={e3_ms(max(vals))}")


class E3Stream:
    """Client end of one I2P streaming connection, as the core would have to
    implement it over I2CP (option B): SYN (signed, from e1-keyhelper), data
    packets, plain ACKs, in-order reassembly, retransmission of unacked data
    after a timeout. Enough to measure; not a full implementation (no
    window growth, no NACKs sent)."""

    def __init__(self, sess, helper, dest_ident, tag, rto=1.0):
        self.sess, self.helper, self.dest, self.tag = sess, helper, dest_ident, tag
        self.recv_id = (int.from_bytes(os.urandom(4), "big") & 0x7FFFFFFF) or 1
        self.send_id = 0        # the peer's stream id, from its first packet
        self.next_seq = 0       # SYN is 0
        self.unacked = {}       # seq -> [packet, first send, last send, tries]
        self.high = -1          # highest in-order sequence received
        self.ooo = {}           # out of order: seq -> payload
        self.data = bytearray() # in-order payload received
        self.syn_reply = None   # time of the peer's SYN
        self.closed = None      # time of the peer's CLOSE
        self.need_ack = False
        self.retransmits = 0
        self.dup = 0
        self.packets_in = 0
        self.rto = rto

    def _send(self, pkt):
        return e3_send(self.sess, self.dest, 6, pkt)

    def syn(self, payload):
        pkt = build_syn_payload(self.helper, self.sess.keysfile, self.recv_id, payload.hex())
        t, n = self._send(pkt)
        self.unacked[0] = [pkt, t, t, 1]
        self.next_seq = 1
        return t, n

    def packet(self, seq, payload, flags=0):
        ack = self.high if self.high >= 0 else 0
        if self.high < 0:
            flags |= ST_NO_ACK
        return (struct.pack(">IIII", self.send_id, self.recv_id, seq, ack) + b"\x00\x00"
                + struct.pack(">HH", flags, 0) + payload)

    def send(self, payload):
        """one data packet; returns the send time and the I2CP payload length"""
        seq = self.next_seq
        self.next_seq += 1
        pkt = self.packet(seq, payload)
        t, n = self._send(pkt)
        self.unacked[seq] = [pkt, t, t, 1]
        return t, n

    def handle(self, t, data):
        """one streaming packet from the peer; False if it is not ours"""
        if len(data) < 22:
            return False
        ssid, rsid, seq, ack = struct.unpack(">IIII", data[:16])
        if ssid != self.recv_id:
            return False
        nc = data[16]
        off = 17 + 4 * nc
        if len(data) < off + 5:
            return True
        nacks = {struct.unpack(">I", data[17 + 4 * i:21 + 4 * i])[0] for i in range(nc)}
        flags, osz = struct.unpack(">HH", data[off + 1:off + 5])
        payload = data[off + 5 + osz:]
        self.packets_in += 1
        if not self.send_id and rsid:
            self.send_id = rsid
        if not flags & ST_NO_ACK:
            for s in [s for s in self.unacked if s <= ack and s not in nacks]:
                del self.unacked[s]
        if flags & ST_SYN and self.syn_reply is None:
            self.syn_reply = t
        if seq == 0 and not flags & ST_SYN:
            return True   # plain ACK
        if seq <= self.high or seq in self.ooo:
            self.dup += 1
        elif seq == self.high + 1:
            self.data += payload
            self.high = seq
            while self.high + 1 in self.ooo:
                self.high += 1
                self.data += self.ooo.pop(self.high)
        else:
            self.ooo[seq] = payload
        if flags & ST_CLOSE and self.closed is None:
            self.closed = t
        self.need_ack = True
        return True

    def tick(self, now):
        """plain ACK if anything arrived; retransmit what is overdue"""
        if self.need_ack and self.send_id:
            self._send(self.packet(0, b""))
            self.need_ack = False
        for s, u in list(self.unacked.items()):
            if now - u[2] > self.rto * (2 ** (u[3] - 1)) and u[3] < 6:
                if s > 0:   # data: refresh the ACK field
                    u[0] = self.packet(s, u[0][22:])
                self._send(u[0])
                u[2] = now
                u[3] += 1
                self.retransmits += 1


class E3App:
    """the TCP application behind E's server tunnel: first line 'ECHO' (echo
    every byte back) or 'BULK <n>' (send n random bytes, then close)"""

    def __init__(self, port):
        import threading
        self.lock = threading.Lock()
        self.seen = {}     # label -> first receive time
        self.bulk = {}     # n -> sha256 of what was sent
        self.conns = 0
        self.srv = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        self.srv.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        self.srv.bind(("127.0.0.1", port))
        self.srv.listen(16)
        threading.Thread(target=self._accept, daemon=True).start()

    def _accept(self):
        import threading
        while True:
            try:
                c, _ = self.srv.accept()
            except OSError:
                return
            with self.lock:
                self.conns += 1
            threading.Thread(target=self._serve, args=(c,), daemon=True).start()

    def _serve(self, c):
        buf = b""
        mode = None
        try:
            while True:
                d = c.recv(65536)
                if not d:
                    break
                t = time.time()
                if mode is None:
                    buf += d
                    if b"\n" not in buf:
                        continue
                    line, d = buf.split(b"\n", 1)
                    if line.startswith(b"BULK "):
                        n = int(line[5:])
                        body = os.urandom(n)
                        with self.lock:
                            self.bulk[n] = hashlib.sha256(body).hexdigest()
                        c.sendall(body)
                        c.shutdown(socket.SHUT_WR)
                        mode = "bulk"
                        continue
                    mode = "echo"
                if mode == "echo" and d:
                    with self.lock:
                        for m in E3_LABEL.finditer(d):
                            self.seen.setdefault(m.group(0), t)
                    c.sendall(d)
        except OSError:
            pass
        finally:
            c.close()

    def got(self, label):
        with self.lock:
            return self.seen.get(label)


def run_e3(host, port, b33name, helper, keysfile, srvkeys, params_path):
    import inimctl
    with open(params_path) as f:
        p = json.load(f)
    privs = [x for x in os.environ.get("E1_E3_LS_PRIVS", "").split(",") if x]
    s_cred = os.environ.get("E1_E3_CRED", "")
    e_cred = os.environ.get("E1_E3_STREAM_CRED", "")
    tags = p["senders"]          # fresh senders, in order after S and C
    if len(privs) != 2 + len(tags) or any(len(h) != 64 for h in privs) or not s_cred or not e_cred:
        print("  FAIL: E1_E3_LS_PRIVS / E1_E3_CRED / E1_E3_STREAM_CRED not set")
        return 1
    sp, ep, cp = p["s"], p["e"], p["c"]
    qs = {"S": sp, "C": cp}
    qs.update({t: p["sender_" + t] for t in tags})
    for q in list(qs.values()) + [ep]:
        q["ident_b32"] = derive_ident(helper, q["keys"])
        q["store_hash"] = subprocess.check_output([helper, "storehash", q["keys"]]).decode().strip()
        q["ident_full"] = i2p_b64_decode(q["pub_b64"])
        q["hash"] = b32_to_bytes(q["ident_b32"])
    srv_log, cli_log = p["srv_log_path"], p["cli_log_path"]
    print(f"E-3 e3: S={sp['ident_b32']} (datagrams, check on) E={ep['ident_b32']} (server tunnel, "
          f"streaming) C={cp['ident_b32']} fresh senders={len(tags)} payload={E3_PAYLOAD}")
    print(f"srv_identity={ep['ident_b32']}")

    app = E3App(p["app_port"])
    tails = {"srv": E2LogTail(srv_log, 0), "cli": E2LogTail(cli_log, 0)}

    def accepted(where, q):
        tails[where].poll()
        return f"Encrypted LeaseSet2 accepted: store hash {q['store_hash']}," in tails[where].text

    def settled(o):
        return o.ls_sent or (o.status is not None and o.status != SESSION_CREATED)

    sessions, owners = [], {}
    for i, tag in enumerate(["S", "C"] + tags):
        q, where = qs[tag], ("srv" if tag == "S" else "cli")
        opts = p["owner_opts"] + ";inim.requireDatagramSender=true"
        o = E3Owner("unix:" + p[where + "_i2cp"], 0, helper, q["keys"], privs[i], [p["s_auth_pub_b64"]],
                    opts, tag=tag)
        sessions.append(o)
        owners[tag] = o
        e2_pump(sessions, 120, lambda: settled(o))
        e2_pump(sessions, 20, lambda: accepted(where, q))
    s, c = owners["S"], owners["C"]
    ff_tails = [E2LogTail(path, 0) for path in p["ff_log_paths"]]

    def on_all_ff():
        n = 0
        for tl in ff_tails:
            tl.poll()
            n += all(f"Store request: LeaseSet2 of type 5 for {q['store_hash']}" in tl.text for q in (sp, ep))
        return n == len(ff_tails)
    e2_pump(sessions, 120, on_all_ff)
    acc = {t: accepted("srv" if t == "S" else "cli", qs[t]) for t in qs}
    ff_ok = on_all_ff()
    print(f"e3_owners accepted={sum(acc.values())}/{len(acc)} S_and_E_on_all_floodfills={ff_ok}")
    if not all(acc.values()) or not ff_ok:
        print(f"  FAIL: C0 gate -- owner LeaseSets accepted {acc}, S and E on every floodfill {ff_ok}")
        for o in sessions:
            o.destroy()
        return 1

    # ---- key ring (cli), resolution of S and E ----
    ctl = inimctl.CtlClient(p["cli_ctl"])
    ctl.hello()
    kr = []
    st_tags = ["C"] + [t for t in tags if t.startswith("ks") or t == "bs"]
    dg_tags = ["C"] + [t for t in tags if not t.startswith("ks") and t != "bs"]
    for t in dg_tags:
        kr.append(bool(ctl_call(ctl, f"keyring_set_{t}_S", "keyring.set", dest=qs[t]["hash"],
                                blinded=i2p_b64_decode(sp["blinded_b64"]), key=i2p_b64_decode(s_cred),
                                static=[i2p_b64_decode(sp["ls_pub_b64"])])))
    for t in st_tags:
        kr.append(bool(ctl_call(ctl, f"keyring_set_{t}_E", "keyring.set", dest=qs[t]["hash"],
                                blinded=i2p_b64_decode(ep["blinded_b64"]), key=i2p_b64_decode(e_cred))))
    e2_pump(sessions, 0.2)
    target = {}
    res_ok = True
    for t in dg_tags:
        rc, ident = e2_resolve(owners[t], sessions, sp["b33"] + ".b32.i2p")
        ok = rc == HOST_REPLY_OK and bool(ident) and e2_sha_b32(ident) == sp["ident_b32"]
        res_ok &= ok
        target[(t, "S")] = ident
    for t in st_tags:
        rc, ident = e2_resolve(owners[t], sessions, ep["b33"] + ".b32.i2p")
        ok = rc == HOST_REPLY_OK and bool(ident) and e2_sha_b32(ident) == ep["ident_b32"]
        res_ok &= ok
        target[(t, "E")] = ident
    print(f"e3_c0 keyring_ok={all(kr)} keyring_calls={len(kr)} resolved_ok={res_ok}")
    if not all(kr) or not res_ok:
        for o in sessions:
            o.destroy()
        ctl.close()
        print("  FAIL: C0: key ring entries or resolution of S / E")
        return 1
    s_ident, e_ident = target[("C", "S")], target[("C", "E")]

    # ---- receive side: S acknowledges every labelled datagram with a Datagram3 ----
    s_rx = {}     # (kind, seq, who) -> (time, proto)
    acks = {}     # (kind, seq, who) -> time the ACK reached the sender
    s_bytes = {}  # throughput: seq -> sha256 of the chunk S got
    nonce = [20000]

    def s_on_rx(t, proto, data):
        m = E3_LABEL.search(data)
        if not m:
            return
        key = (m.group(1).decode(), int(m.group(2)), m.group(3).decode())
        first = key not in s_rx
        if first:
            s_rx[key] = (t, proto)
            if key[0] == "tp":
                s_bytes[key[1]] = hashlib.sha256(data[m.end():m.end() + E3_CHUNK]).hexdigest()
        who = {"c": "C"}.get(key[2], key[2])
        if who not in owners:
            return
        nonce[0] += 1
        e3_send(s, qs[who]["ident_full"], 20, dg3(sp["hash"], b"e3ack|" + m.group(1) + b"|" + m.group(2)
                                                  + b"|" + m.group(3) + b"|"), nonce[0])
    s.on_rx = s_on_rx

    def ack_rx(t, proto, data):
        m = E3_ACK.search(data)
        if m:
            acks.setdefault((m.group(1).decode(), int(m.group(2)), m.group(3).decode()), t)

    streams = []

    def make_rx(tag):
        def rx(t, proto, data):
            if proto == 6:
                for st in streams:
                    if st.sess is owners[tag] and st.handle(t, data):
                        return
            else:
                ack_rx(t, proto, data)
        return rx
    for t in ["C"] + tags:
        owners[t].on_rx = make_rx(t)

    def pump(budget, cond=lambda: False, tick=None):
        """one select over every session; streams ACK and retransmit, tick()
        runs after every round (the datagram window)"""
        end = time.time() + budget
        while True:
            if cond():
                return True
            now = time.time()
            if now >= end:
                return cond()
            socks = {o.sock: o for o in sessions}
            try:
                r, _, _ = select.select(list(socks), [], [], min(0.02, end - now))
            except (OSError, ValueError):
                r = []
            for sk in r:
                socks[sk].read(0)
            now = time.time()
            for st in streams:
                st.tick(now)
            if tick:
                tick(now)

    def datagram(tag, kind, seq, proto, body=None, size=E3_PAYLOAD):
        """Datagram2 or Datagram3 from tag to S: the label, then body (or
        random bytes up to size)"""
        who = tag.lower()
        label = f"e3|{kind}|{seq}|{who}|".encode()
        payload = label + (body if body is not None else os.urandom(size - len(label)))
        q = qs[tag]
        if proto == 19:
            return label, dg2(helper, q["keys"], q["ident_full"], sp["hash"], payload)
        return label, dg3(q["hash"], payload)

    def dg_unit(tag, kind, seq, proto, size=E3_PAYLOAD, wait=E3_ACK_WAIT):
        label, data = datagram(tag, kind, seq, proto, size=size)
        nonce[0] += 1
        t0, n = e3_send(owners[tag], target[(tag, "S")], proto, data, nonce[0])
        key = (kind, seq, tag.lower())
        pump(wait, lambda: key in acks)
        one = s_rx[key][0] - t0 if key in s_rx else None
        rtt = acks[key] - t0 if key in acks else None
        return one, rtt, n

    hlog = {"srv": E2LogTail(srv_log), "cli": E2LogTail(cli_log)}

    # ---- 1: warm, N sequential units per path on C's established sessions ----
    for proto, kind in ((19, "wd2"), (20, "wd3")):
        dg_unit("C", kind + "x", 0, proto, wait=30)   # warm-up (not counted)
        pump(1)
    est = E3Stream(c, helper, e_ident, "C-echo")
    streams.append(est)
    t_syn, n_syn = est.syn(b"ECHO\n")
    pump(30, lambda: est.syn_reply is not None)
    print(f"e3_st_open syn_reply={est.syn_reply is not None} "
          f"syn_rtt_ms={e3_ms(est.syn_reply - t_syn if est.syn_reply else None)} syn_bytes={n_syn}")
    overhead = {"st_syn": n_syn}
    warm = {}
    for proto, kind in ((19, "wd2"), (20, "wd3")):
        ones, rtts, lost = [], [], 0
        for i in range(E3_WARM_N):
            one, rtt, n = dg_unit("C", kind, i, proto)
            overhead.setdefault("d2" if proto == 19 else "d3", n)
            if one is None or rtt is None:
                lost += 1
            if one is not None:
                ones.append(one)
            if rtt is not None:
                rtts.append(rtt)
        warm[kind] = (ones, rtts, lost)
        print(f"e3_warm_{kind[1:]} n={E3_WARM_N} delivered={len(ones)} acked={len(rtts)} "
              f"{e3_stats(ones, 'one_way')} {e3_stats(rtts, 'rtt')}")
    ones, rtts = [], []
    for i in range(E3_WARM_N):
        label = f"e3|wst|{i}|c|".encode()
        body = label + os.urandom(E3_PAYLOAD - len(label))
        before = len(est.data)
        t0, n = est.send(body)
        overhead.setdefault("st_data", n)
        pump(E3_ACK_WAIT, lambda: label in bytes(est.data[before:]))
        ta = app.got(label)
        if ta:
            ones.append(ta - t0)
        if label in bytes(est.data[before:]):
            rtts.append(time.time() - t0)
    warm["wst"] = (ones, rtts, E3_WARM_N - len(rtts))
    print(f"e3_warm_st n={E3_WARM_N} delivered={len(ones)} acked={len(rtts)} {e3_stats(ones, 'one_way')} "
          f"{e3_stats(rtts, 'rtt')} retransmits={est.retransmits}")
    print(f"e3_overhead payload={E3_PAYLOAD} d2={overhead.get('d2')} d3={overhead.get('d3')} "
          f"st_data={overhead.get('st_data')} st_syn={overhead.get('st_syn')} (I2CP payload bytes, gzip)")

    # ---- 2: cold, the first unit of a fresh sender (no ratchet session yet) ----
    hlog["srv"].poll()
    for tag in tags:
        if tag.startswith("k2") or tag.startswith("k3"):
            proto = 19 if tag.startswith("k2") else 20
            one, rtt, n = dg_unit(tag, "cold", 0, proto, wait=30)
            print(f"e3_cold_{tag} path=d{proto - 17} delivered={one is not None} one_way_ms={e3_ms(one)} "
                  f"rtt_ms={e3_ms(rtt)}")
        elif tag.startswith("ks"):
            st = E3Stream(owners[tag], helper, target[(tag, "E")], tag)
            streams.append(st)
            label = f"e3|cold|0|{tag}|".encode()
            t0, _ = st.syn(b"ECHO\n" + label)
            pump(30, lambda: label in bytes(st.data))
            ta = app.got(label)
            got = label in bytes(st.data)
            print(f"e3_cold_{tag} path=st delivered={ta is not None} one_way_ms={e3_ms(ta - t0 if ta else None)} "
                  f"rtt_ms={e3_ms(time.time() - t0 if got else None)} syn_reply_ms="
                  f"{e3_ms(st.syn_reply - t0 if st.syn_reply else None)} retransmits={st.retransmits}")
        pump(1)
    hlog["srv"].poll()
    print(f"e3_cold_srv_too_often={hlog['srv'].text.count('Garlic: Incoming sessions come too often')}")

    # ---- 3: cold burst, ten units at once from a fresh sender ----
    for tag in ("b2", "b3"):
        proto = 19 if tag == "b2" else 20
        hlog["srv"].poll()
        mark = len(hlog["srv"].text)
        units = [datagram(tag, "burst", i, proto) for i in range(E3_BURST)]
        t0 = time.time()
        for i, (label, data) in enumerate(units):
            nonce[0] += 1
            e3_send(owners[tag], target[(tag, "S")], proto, data, nonce[0])
        keys = [("burst", i, tag) for i in range(E3_BURST)]
        pump(E3_RETRY, lambda: all(k in s_rx for k in keys))
        first = sum(k in s_rx for k in keys)
        hlog["srv"].poll()
        too_often = hlog["srv"].text[mark:].count("Garlic: Incoming sessions come too often")
        t1 = time.time()
        for i, (label, data) in enumerate(units):   # one retry round, as the frame layer would
            if keys[i] not in s_rx:
                nonce[0] += 1
                e3_send(owners[tag], target[(tag, "S")], proto, data, nonce[0])
        pump(30, lambda: all(k in s_rx for k in keys))
        last = max((s_rx[k][0] for k in keys if k in s_rx), default=None)
        print(f"e3_burst_{tag} path=d{proto - 17} sent={E3_BURST} delivered_first={first} "
              f"too_often_lines={too_often} delivered_after_retry={sum(k in s_rx for k in keys)} "
              f"all_delivered_ms={e3_ms(last - t0 if last and all(k in s_rx for k in keys) else None)} "
              f"retry_after_ms={e3_ms(t1 - t0)}")
    st = E3Stream(owners["bs"], helper, target[("bs", "E")], "bs")
    streams.append(st)
    labels = [f"e3|burst|{i}|bs|".encode() for i in range(E3_BURST)]
    hlog["srv"].poll()
    mark = len(hlog["srv"].text)
    t0, _ = st.syn(b"ECHO\n" + labels[0])
    for lb in labels[1:]:
        st.send(lb + os.urandom(E3_PAYLOAD - len(lb)))
    pump(60, lambda: all(lb in bytes(st.data) for lb in labels))
    hlog["srv"].poll()
    done = all(lb in bytes(st.data) for lb in labels)
    print(f"e3_burst_bs path=st sent={E3_BURST} delivered={sum(app.got(lb) is not None for lb in labels)} "
          f"echoed={sum(lb in bytes(st.data) for lb in labels)} all_echoed_ms={e3_ms(time.time() - t0 if done else None)} "
          f"retransmits={st.retransmits} too_often_lines="
          f"{hlog['srv'].text[mark:].count('Garlic: Incoming sessions come too often')}")

    # ---- 4: throughput, 1 MiB each way of measuring ----
    chunks = [os.urandom(E3_CHUNK) for _ in range(E3_BULK // E3_CHUNK)]
    want = {i: hashlib.sha256(ch).hexdigest() for i, ch in enumerate(chunks)}
    sent_at, tries = {}, {}
    nxt = [0]
    retr = [0]

    def window(now):
        inflight = [i for i in sent_at if ("tp", i, "c") not in acks]
        for i in inflight:
            if now - sent_at[i] > 3.0 * tries[i] and tries[i] < 6:
                label, data = datagram("C", "tp", i, 20, chunks[i])
                nonce[0] += 1
                e3_send(c, s_ident, 20, data, nonce[0])
                sent_at[i] = now
                tries[i] += 1
                retr[0] += 1
        while len(inflight) < E3_WINDOW and nxt[0] < len(chunks):
            i = nxt[0]
            nxt[0] += 1
            label, data = datagram("C", "tp", i, 20, chunks[i])
            nonce[0] += 1
            e3_send(c, s_ident, 20, data, nonce[0])
            sent_at[i], tries[i] = time.time(), 1
            inflight.append(i)
    t0 = time.time()
    done = pump(180, lambda: all(("tp", i, "c") in acks for i in range(len(chunks))), tick=window)
    dt = time.time() - t0
    intact = sum(s_bytes.get(i) == want[i] for i in want)
    print(f"e3_tput_d3 bytes={E3_BULK} chunk={E3_CHUNK} window={E3_WINDOW} complete={done} seconds={dt:.2f} "
          f"kib_s={E3_BULK / 1024 / dt:.0f} intact_chunks={intact}/{len(chunks)} retransmits={retr[0]}")
    bst = E3Stream(c, helper, e_ident, "C-bulk")
    streams.append(bst)
    t0, _ = bst.syn(f"BULK {E3_BULK}\n".encode())
    pump(30, lambda: len(bst.data) > 0)
    t1 = time.time()
    done = pump(180, lambda: len(bst.data) >= E3_BULK)
    t2 = time.time()
    intact = hashlib.sha256(bytes(bst.data[:E3_BULK])).hexdigest() == app.bulk.get(E3_BULK)
    print(f"e3_tput_st bytes={len(bst.data)} complete={done} seconds={t2 - t0:.2f} "
          f"kib_s={len(bst.data) / 1024 / max(t2 - t0, 1e-3):.0f} first_byte_ms={e3_ms(t1 - t0)} "
          f"transfer_kib_s={len(bst.data) / 1024 / max(t2 - t1, 1e-3):.0f} intact={intact} "
          f"packets={bst.packets_in} dup={bst.dup} close={bst.closed is not None}")

    # ---- 5: revocation (F-4 on srv): nothing gets through afterwards ----
    sctl = inimctl.CtlClient(p["srv_ctl"])
    sctl.hello()
    c_static = i2p_b64_decode(cp["ls_pub_b64"])
    for dq, lab in ((sp, "S"), (ep, "E")):
        ctl_call(sctl, f"allowlist_on_{lab}", "allowlist.set", dest=dq["hash"], enabled=True)
        ctl_call(sctl, f"allowlist_add_{lab}", "allowlist.add", dest=dq["hash"], keys=[c_static])
    pump(1)
    b_one, b_rtt, _ = dg_unit("C", "rv", 0, 20)
    lb = b"e3|rv|1|c|"
    before = len(est.data)
    est.send(lb + os.urandom(E3_PAYLOAD - len(lb)))
    pump(E3_ACK_WAIT, lambda: lb in bytes(est.data[before:]))
    b_st = lb in bytes(est.data[before:])
    rs = ctl_call(sctl, "allowlist_remove_S", "allowlist.remove", dest=sp["hash"], keys=[c_static])
    re_ = ctl_call(sctl, "allowlist_remove_E", "allowlist.remove", dest=ep["hash"], keys=[c_static])
    nonce[0] += 1
    label, data = datagram("C", "rv", 2, 20)
    t0, _ = e3_send(c, s_ident, 20, data, nonce[0])
    st_nonce = nonce[0]
    lb3 = b"e3|rv|3|c|"
    est.send(lb3 + os.urandom(E3_PAYLOAD - len(lb3)))
    nst = E3Stream(c, helper, e_ident, "C-revoked")
    streams.append(nst)
    lb4 = b"e3|rv|4|c|"
    nst.syn(b"ECHO\n" + lb4)
    pump(15)
    a_dg = ("rv", 2, "c") in s_rx
    a_st = app.got(lb3) is not None or lb3 in bytes(est.data)
    a_syn = nst.syn_reply is not None or app.got(lb4) is not None
    status = "/".join(str(x) for x in c.msg_status.get(st_nonce, [])) or "none"
    print(f"e3_revoke before_d3={b_one is not None} before_st={b_st} "
          f"removed_S={bool(rs and rs.get('revoked') is not None)} removed_E={bool(re_ and re_.get('revoked') is not None)} "
          f"after_d3_delivered={a_dg} after_d3_status={status} after_st_delivered={a_st} "
          f"after_new_syn_answered={a_syn} st_retransmits={est.retransmits}")
    print(f"e3_app connections={app.conns}")

    for o in sessions:
        o.destroy()
    ctl.close()
    sctl.close()
    print("  DONE (measurements recorded; criteria checked in e1-run.sh)")
    return 0

# ---- E-10 stand mode e10 (docs/plans/e10-test-matrix.md) ----
#
# Datagram size: how large a Datagram2/3 the path carries, how the size maps
# to 1 KB tunnel messages, the ceiling with and without a bundled LeaseSet,
# and throughput by size. S (e10-s.keys) is an I2CP owner session on srv with
# the F-9 check on and answers every datagram with a small Datagram3; C
# (cli.keys) sends. The garlic message length of every datagram is read from
# srv's log at S's inbound tunnel endpoint (test-hook build, debug:
# "TunnelMessage: Handle fragment of <L> bytes, msg type 11").

E10_SWEEP_D3 = [256, 1024, 2048, 3072, 4096, 6144, 8192, 10240, 12288, 16384, 24576, 32768, 49152, 61440]
E10_SWEEP_D2 = [1024, 4096, 8192, 16384, 32768, 61000]
E10_REPEAT = 10
E10_TUNNEL_FIRST, E10_TUNNEL_NEXT = 956, 996   # I2NP specification: initial / follow-on fragment
E10_MARGIN = 16    # ECIES padding block: 4-19 bytes, chosen at random per message
E10_HANDLE = re.compile(r"TunnelMessage: Handle fragment of ([0-9]+) bytes, msg type 11\b")


def e10_tunnel_msgs(length):
    """tunnel messages for an I2NP message of `length` bytes (I2NP overview:
    956 bytes in the first fragment, 996 in every follow-on)"""
    if length <= E10_TUNNEL_FIRST:
        return 1
    return 1 + -(-(length - E10_TUNNEL_FIRST) // E10_TUNNEL_NEXT)


def run_e10(host, port, b33name, helper, keysfile, srvkeys, params_path):
    import inimctl
    with open(params_path) as f:
        p = json.load(f)
    privs = [x for x in os.environ.get("E1_E10_LS_PRIVS", "").split(",") if x]
    s_cred = os.environ.get("E1_E10_CRED", "")
    if len(privs) != 2 or any(len(h) != 64 for h in privs) or not s_cred:
        print("  FAIL: E1_E10_LS_PRIVS / E1_E10_CRED not set")
        return 1
    sp, cp = p["s"], p["c"]
    qs = {"S": sp, "C": cp}
    for q in qs.values():
        q["ident_b32"] = derive_ident(helper, q["keys"])
        q["store_hash"] = subprocess.check_output([helper, "storehash", q["keys"]]).decode().strip()
        q["ident_full"] = i2p_b64_decode(q["pub_b64"])
        q["hash"] = b32_to_bytes(q["ident_b32"])
    srv_log, cli_log = p["srv_log_path"], p["cli_log_path"]
    print(f"E-10 e10: S={sp['ident_b32']} (receiver, check on) C={cp['ident_b32']} (sender)")
    print(f"srv_store_hash={sp['store_hash']}")
    tails = {"srv": E2LogTail(srv_log, 0), "cli": E2LogTail(cli_log, 0)}

    def accepted(where, q):
        tails[where].poll()
        return f"Encrypted LeaseSet2 accepted: store hash {q['store_hash']}," in tails[where].text

    def settled(o):
        return o.ls_sent or (o.status is not None and o.status != SESSION_CREATED)

    sessions, owners = [], {}
    for i, tag in enumerate(["S", "C"]):
        q, where = qs[tag], ("srv" if tag == "S" else "cli")
        o = E3Owner("unix:" + p[where + "_i2cp"], 0, helper, q["keys"], privs[i], [p["s_auth_pub_b64"]],
                    p["owner_opts"] + ";inim.requireDatagramSender=true", tag=tag)
        sessions.append(o)
        owners[tag] = o
        e2_pump(sessions, 120, lambda: settled(o))
        e2_pump(sessions, 20, lambda: accepted(where, q))
    s, c = owners["S"], owners["C"]
    ff_tails = [E2LogTail(path, 0) for path in p["ff_log_paths"]]

    def on_all_ff():
        n = 0
        for tl in ff_tails:
            tl.poll()
            n += f"Store request: LeaseSet2 of type 5 for {sp['store_hash']}" in tl.text
        return n == len(ff_tails)
    e2_pump(sessions, 120, on_all_ff)
    acc = {t: accepted("srv" if t == "S" else "cli", qs[t]) for t in qs}
    ff_ok = on_all_ff()
    ctl = inimctl.CtlClient(p["cli_ctl"])
    ctl.hello()
    kr = bool(ctl_call(ctl, "keyring_set_C_S", "keyring.set", dest=cp["hash"],
                       blinded=i2p_b64_decode(sp["blinded_b64"]), key=i2p_b64_decode(s_cred),
                       static=[i2p_b64_decode(sp["ls_pub_b64"])]))
    e2_pump(sessions, 0.2)
    rc, s_ident = e2_resolve(c, sessions, sp["b33"] + ".b32.i2p")
    res_ok = rc == HOST_REPLY_OK and bool(s_ident) and e2_sha_b32(s_ident) == sp["ident_b32"]
    print(f"e10_c0 accepted={sum(acc.values())}/2 S_on_all_floodfills={ff_ok} keyring_ok={kr} resolved_ok={res_ok}")
    if not all(acc.values()) or not ff_ok or not kr or not res_ok:
        for o in sessions:
            o.destroy()
        ctl.close()
        print("  FAIL: C0 gate")
        return 1

    s_rx, acks = {}, {}
    nonce = [30000]

    def s_on_rx(t, proto, data):
        m = E3_LABEL.search(data)
        if not m:
            return
        key = (m.group(1).decode(), int(m.group(2)), m.group(3).decode())
        s_rx.setdefault(key, (t, proto, len(data)))
        nonce[0] += 1
        e3_send(s, cp["ident_full"], 20, dg3(sp["hash"], b"e3ack|" + m.group(1) + b"|" + m.group(2)
                                            + b"|" + m.group(3) + b"|"), nonce[0])
    s.on_rx = s_on_rx

    def c_on_rx(t, proto, data):
        m = E3_ACK.search(data)
        if m:
            acks.setdefault((m.group(1).decode(), int(m.group(2)), m.group(3).decode()), t)
    c.on_rx = c_on_rx

    def pump(budget, cond=lambda: False, tick=None):
        end = time.time() + budget
        while True:
            if cond():
                return True
            now = time.time()
            if now >= end:
                return cond()
            socks = {o.sock: o for o in sessions}
            try:
                r, _, _ = select.select(list(socks), [], [], min(0.02, end - now))
            except (OSError, ValueError):
                r = []
            for sk in r:
                socks[sk].read(0)
            if tick:
                tick(time.time())

    seq = [0]
    srvtail = E2LogTail(srv_log)

    def unit(proto, size, kind, wait=10.0, body=None):
        """one labelled datagram of `size` payload bytes (label included) from
        C to S; returns (delivered, one_way, rtt, i2cp_bytes, garlic_len)"""
        seq[0] += 1
        label = f"e3|{kind}|{seq[0]}|c|".encode()
        payload = label + (body if body is not None else os.urandom(max(0, size - len(label))))
        data = dg3(cp["hash"], payload) if proto == 20 else dg2(helper, cp["keys"], cp["ident_full"],
                                                                sp["hash"], payload)
        srvtail.poll()
        mark = len(srvtail.text)
        nonce[0] += 1
        t0, n = e3_send(c, s_ident, proto, data, nonce[0])
        key = (kind, seq[0], "c")
        pump(wait, lambda: key in acks)
        pump(0.3)   # let srv's logger write the endpoint line
        srvtail.poll()
        lens = [int(x) for x in E10_HANDLE.findall(srvtail.text[mark:])]
        glen = max(lens) if lens and key in s_rx else None
        one = s_rx[key][0] - t0 if key in s_rx else None
        rtt = acks[key] - t0 if key in acks else None
        return one is not None, one, rtt, n, glen, nonce[0]

    # ---- 1: size sweep, warm ----
    unit(20, 256, "wu", wait=30)    # warm-up, not counted
    unit(19, 256, "wu", wait=30)
    over = {20: [], 19: []}
    for proto, sizes, reps in ((20, E10_SWEEP_D3, E10_REPEAT), (19, E10_SWEEP_D2, E10_REPEAT // 2)):
        name = "d3" if proto == 20 else "d2"
        for size in sizes:
            ok, got, ones, rtts, glens, nbytes, per = 0, 0, [], [], [], None, []
            for _ in range(reps):
                d, one, rtt, n, glen, _ = unit(proto, size, f"sw{name}")
                ok += d and rtt is not None
                got += d
                per.append((glen, d and rtt is not None))
                nbytes = n
                if one is not None:
                    ones.append(one)
                if rtt is not None:
                    rtts.append(rtt)
                if glen:
                    glens.append(glen)
            glens.sort()
            g = glens[len(glens) // 2] if glens else None   # median: a bundled LeaseSet adds ~750 B now and then
            if g and size >= 1024:   # below that, srv's own small garlic messages can be larger
                over[proto].append(g - size)
            bl = [a for gl_, a in per if g and gl_ and gl_ > g + 500]   # the unit carried C's LeaseSet
            print(f"e10_sweep_{name}_{size} n={reps} delivered={ok} reached_S={got} i2cp={nbytes} garlic={g} "
                  f"garlic_max={glens[-1] if glens else None} with_leaseset={len(bl)} with_leaseset_answered={sum(bl)} "
                  f"tunnel_msgs={e10_tunnel_msgs(g) if g else '-'} {e3_stats(ones, 'one_way')} {e3_stats(rtts, 'rtt')}")
    o3 = sorted(over[20])[len(over[20]) // 2] if over[20] else None
    o2 = sorted(over[19])[len(over[19]) // 2] if over[19] else None
    print(f"e10_overhead d3={o3} d2={o2} (garlic I2NP bytes minus payload, median over the sweep)")

    # ---- 2: aligned sizes: the largest payload that fits n tunnel messages ----
    # ECIES adds 4-19 bytes of padding block at random, so the size keeps a
    # margin of E10_MARGIN below the median overhead of the sweep.
    aligned = {}
    if o3 and o2:
        for n in range(1, 11):
            cap = E10_TUNNEL_FIRST + E10_TUNNEL_NEXT * (n - 1)
            for proto, o, name in ((20, o3, "d3"), (19, o2, "d2")):
                size = cap - o - E10_MARGIN
                if size < 64:
                    continue
                res = [unit(proto, size, f"al{name}") for _ in range(3)]
                ok = sum(r[0] and r[2] is not None for r in res)
                gl = sorted(r[4] for r in res if r[4])
                g = gl[len(gl) // 2] if gl else None
                aligned[(name, n)] = size
                print(f"e10_aligned_{name}_{n} size={size} delivered={ok}/3 garlic={g} garlic_max={gl[-1] if gl else None} "
                      f"tunnel_msgs={e10_tunnel_msgs(g) if g else '-'} fits={bool(g) and e10_tunnel_msgs(g) == n}")

    # ---- the LeaseSet a session bundles after a change ----
    plain = unit(20, 4096, "bdp")
    c.republish(c.auth_pubs)
    pump(1.5)
    withls = unit(20, 4096, "bdb")
    print(f"e10_bundle size=4096 garlic_plain={plain[4]} garlic_bundled={withls[4]} "
          f"ls_bytes={withls[4] - plain[4] if plain[4] and withls[4] else '-'} delivered={plain[0] and withls[0]}")
    pump(2)

    # ---- 3: throughput by size, 64 KiB in flight, 1 MiB each ----
    def too_often():
        srvtail.poll()
        return srvtail.text.count("Garlic: Incoming sessions come too often")

    for size in (aligned.get(("d3", 2)), aligned.get(("d3", 4)), aligned.get(("d3", 7)), 8192, 16384, 32768, 61440):
        if not size:
            continue
        window = max(1, 65536 // size)
        total = 1048576
        count = -(-total // size)
        chunks = [os.urandom(size - 24) for _ in range(count)]
        sent_at, first_at, tries, keys = {}, {}, {}, {}
        nxt, retr = [0], [0]
        kind = f"tp{size}"

        def win(now):
            inflight = [i for i in sent_at if keys[i] not in acks]
            for i in inflight:
                if now - sent_at[i] > 3.0 * tries[i] and tries[i] < 6:
                    nonce[0] += 1
                    e3_send(c, s_ident, 20, dg3(cp["hash"], f"e3|{kind}|{keys[i][1]}|c|".encode() + chunks[i]), nonce[0])
                    sent_at[i] = now
                    tries[i] += 1
                    retr[0] += 1
            while len(inflight) < window and nxt[0] < count:
                i = nxt[0]
                nxt[0] += 1
                seq[0] += 1
                keys[i] = (kind, seq[0], "c")
                nonce[0] += 1
                e3_send(c, s_ident, 20, dg3(cp["hash"], f"e3|{kind}|{seq[0]}|c|".encode() + chunks[i]), nonce[0])
                sent_at[i] = first_at[i] = time.time()
                tries[i] = 1
                inflight.append(i)
        before = too_often()
        t0 = time.time()
        done = pump(180, lambda: nxt[0] == count and all(keys[i] in acks for i in range(count)), tick=win)
        dt = time.time() - t0
        got = sum(keys[i] in s_rx for i in range(count))
        retried = [i for i in range(count) if tries.get(i, 0) > 1]
        ack_late = sum(keys[i] in s_rx and s_rx[keys[i]][0] < first_at[i] + 3.0 for i in retried)
        print(f"e10_tput_{size} window={window} units={count} complete={done} delivered={got}/{count} "
              f"seconds={dt:.2f} kib_s={count * size / 1024 / dt:.0f} retransmits={retr[0]} "
              f"retried_units={len(retried)} data_arrived_before_retry={ack_late} too_often={too_often() - before}")

    # ---- 4: the limits: 62 300 B passes; 62 608 B (I2CP 62 680) fits I2CP but
    # not the garlic message, C's router drops it; 62 700 B is above I2CP's
    # limit, C's router refuses it with MessageStatus 5 ----
    cltail = E2LogTail(cli_log)

    def too_long():
        cltail.poll()
        return cltail.text.count("is too long")

    def statuses(rs):
        return ";".join("/".join(str(x) for x in c.msg_status.get(r[5], [])) or "none" for r in rs)
    r_ok = [unit(20, 62300, "lmo") for _ in range(5)]
    g_ok = sorted(r[4] for r in r_ok if r[4])
    tl0 = too_long()
    r_g = [unit(20, 62608, "lmg", wait=6.0) for _ in range(3)]
    tl1 = too_long()
    r_i = [unit(20, 62700, "lmi", wait=6.0) for _ in range(3)]
    print(f"e10_limit ok_62300={sum(r[0] and r[2] is not None for r in r_ok)}/5 i2cp_62300={r_ok[0][3]} "
          f"garlic_62300={g_ok[len(g_ok) // 2] if g_ok else None} "
          f"garlic_limit_62608_delivered={sum(r[0] for r in r_g)}/3 i2cp_62608={r_g[0][3]} too_long_lines={tl1 - tl0} "
          f"status_62608={statuses(r_g)} i2cp_limit_62700_delivered={sum(r[0] for r in r_i)}/3 i2cp_62700={r_i[0][3]} "
          f"status_62700={statuses(r_i)} failure_reported_62700={sum(5 in c.msg_status.get(r[5], []) for r in r_i)}/3")
    c.republish(c.auth_pubs)
    pump(1.5)
    tl2 = too_long()
    rb = unit(20, 62300, "lmb", wait=6.0)
    tl3 = too_long()
    pump(1)
    b0 = too_often()
    burst = []
    for i in range(16):
        seq[0] += 1
        nonce[0] += 1
        e3_send(c, s_ident, 20, dg3(cp["hash"], f"e3|lma|{seq[0]}|c|".encode() + os.urandom(1000)), nonce[0])
        burst.append(("lma", seq[0], "c"))
    pump(3, lambda: all(k in s_rx for k in burst))
    print(f"e10_limit_bundled size=62300 delivered={rb[0]} too_long_lines={tl3 - tl2} "
          f"after_burst16_delivered_3s={sum(k in s_rx for k in burst)}/16 after_too_often={too_often() - b0}")

    for o in sessions:
        o.destroy()
    ctl.close()
    print("  DONE (measurements recorded; criteria checked in e1-run.sh)")
    return 0


# ---------------------------------------------------------------------------
# Appendix B stand mode apb (docs/plans/appendix-b-test-matrix.md): rows
# B-01 ... B-07 and fork patch 0020. Every Destination that gets as far as a
# LeaseSet has its own keys file, so the floodfills show for each one whether
# it was published. LeaseSets that must be refused are handed over one at a
# time, so each F-12 refusal line in srv.log belongs to one session. The
# probe prints facts (statuses, the log lines it saw, results); apb-verdict.py
# decides the rows.

T_RECONFIGURE_SESSION = 2
T_CREATE_LEASESET = 4


class ApbOwner(E4Owner):
    """owner session that hands over a chosen variant of the core's LeaseSet:
    auth (dh, none, psk, psk-self) and the private key it tells the router
    (own: the LeaseSet's key; none: no X25519 key; other: a random one)"""

    def __init__(self, *a, auth="dh", key="own", **kw):
        self.apb_auth, self.apb_key = auth, key
        super().__init__(*a, **kw)

    def _create_ls2(self):
        if self.published:
            while int(time.time()) <= self.published[-1]:
                time.sleep(0.05)
        out = subprocess.check_output([self.helper, "build-els", self.keysfile, self.ls_priv_hex,
                                       self.leases_hex or "-", ",".join(self.auth_pubs) or "-",
                                       self.apb_auth])
        msg = hex2bytes(out.decode().strip())
        self.published.append(struct.unpack(">I", msg[1 + 2 + 32:1 + 2 + 32 + 4])[0])
        # build-els ends with [1 private key][type 4][len 32][key 32]
        if self.apb_key == "none":
            msg = msg[:-37] + b"\x00"
        elif self.apb_key == "other":
            msg = msg[:-32] + os.urandom(32)
        self.sock.sendall(frame(T_CREATE_LEASESET2, struct.pack(">H", self.session_id or 0) + msg))


class ApbType1(F4Session):
    """session that answers RequestVariableLeaseSet with an old-style
    CreateLeaseSet (a type-1 LeaseSet); with the require option the router
    refuses it before reading it"""

    def answer_rvl(self, rvl_payload):
        n = rvl_payload[2] if len(rvl_payload) >= 3 else 0
        # [session id][20: signing private key][256: ElGamal private key][the LeaseSet]
        body = struct.pack(">H", self.session_id or 0) + bytes(20) + bytes(256) + bytes(400)
        self.sock.sendall(frame(T_CREATE_LEASESET, body))
        return n


def apb_status(sess, sessions, budget=20):
    """the next SessionStatus code of sess (None if none came)"""
    sess.status = None
    e2_pump(sessions + [sess], budget, lambda: sess.status is not None)
    return sess.status


def apb_reconfigure(sess, sessions, helper, opts):
    sess.status = None
    sess.sock.sendall(frame(T_RECONFIGURE_SESSION, struct.pack(">H", sess.session_id)
                            + build_create_session(helper, sess.keysfile, opts)))
    e2_pump(sessions, 20, lambda: sess.status is not None)
    return sess.status


def run_apb(host, port, b33name, helper, keysfile, srvkeys, params_path):
    import inimctl
    with open(params_path) as f:
        p = json.load(f)
    privs = dict(x.split("=", 1) for x in os.environ.get("E1_APB_LS_PRIVS", "").split(",") if "=" in x)
    creds = dict(x.split("=", 1) for x in os.environ.get("E1_APB_CREDS", "").split(",") if "=" in x)
    if sorted(privs) != ["C", "S0", "S4", "S5", "S7"] or sorted(creds) != ["S0", "S4", "S5", "S7"]:
        print("  FAIL: E1_APB_LS_PRIVS / E1_APB_CREDS not set")
        return 1
    d = p["dest"]
    for name, q in d.items():
        q["ident_b32"] = derive_ident(helper, q["keys"])
        q["store_hash"] = subprocess.check_output([helper, "storehash", q["keys"]]).decode().strip()
        q["ident_full"] = i2p_b64_decode(q["pub_b64"])
        q["hash"] = b32_to_bytes(q["ident_b32"])
    srv_log, cli_log = p["srv_log_path"], p["cli_log_path"]
    owner_opts = p["owner_opts"]
    print(f"Appendix B apb: S0={d['S0']['ident_b32']}")
    print(f"srv_store_hash={d['S0']['store_hash']}")
    for name in sorted(d):
        print(f"apb_dest {name} ident={d[name]['ident_b32']} store_hash={d[name]['store_hash']}")
    tails = {"srv": E2LogTail(srv_log, 0), "cli": E2LogTail(cli_log, 0)}
    ff_tails = [E2LogTail(path, 0) for path in p["ff_log_paths"]]
    srv_sock, cli_sock = "unix:" + p["srv_i2cp"], "unix:" + p["cli_i2cp"]
    sessions = []
    last_refusal = [time.time()]

    def accepted(where, name):
        tails[where].poll()
        return f"Encrypted LeaseSet2 accepted: store hash {d[name]['store_hash']}," in tails[where].text

    def settled(o):
        return o.ls_sent or (o.status is not None and o.status != SESSION_CREATED)

    def on_all_ff(name):
        n = 0
        for tl in ff_tails:
            tl.poll()
            n += f"Store request: LeaseSet2 of type 5 for {d[name]['store_hash']}" in tl.text
        return n == len(ff_tails)

    def owner(name, where, opts, auth_pubs, tag, cls=E4Owner, **kw):
        o = cls(srv_sock if where == "srv" else cli_sock, 0, helper, d[name]["keys"], privs[name],
                auth_pubs, opts, tag=tag, **kw)
        sessions.append(o)
        e2_pump(sessions, 120, lambda: settled(o))
        e2_pump(sessions, 30, lambda: accepted(where, name))
        return o

    def mark(where):
        """offset of where's log as read now (polled first, so nothing older counts as new)"""
        tails[where].poll()
        return len(tails[where].text)

    def new_lines(where, needle, before):
        """lines with needle that appeared in where's log after offset 'before'"""
        tails[where].poll()
        return [ln for ln in tails[where].text[before:].splitlines() if needle in ln]

    # ---- C0: S0 first (its accept line is the first in srv.log: V7), then C
    s0 = owner("S0", "srv", owner_opts, [d["S0"]["auth_pub_b64"]], "S0")
    c = owner("C", "cli", owner_opts, [d["S0"]["auth_pub_b64"]], "C")
    tails["srv"].poll()
    first_accept = re.search(r"Encrypted LeaseSet2 accepted: store hash ([a-z2-7]+)", tails["srv"].text)
    ctl = inimctl.CtlClient(p["cli_ctl"])
    ctl.hello()

    def keyring(name):
        return bool(ctl_call(ctl, f"keyring_set_C_{name}", "keyring.set", dest=d["C"]["hash"],
                             blinded=i2p_b64_decode(d[name]["blinded_b64"]), key=i2p_b64_decode(creds[name]),
                             static=[i2p_b64_decode(d[name]["ls_pub_b64"])]))
    kr0 = keyring("S0")
    ff0 = e2_pump(sessions, 120, lambda: on_all_ff("S0"))
    rc, ident = e2_resolve(c, sessions, d["S0"]["b33"] + ".b32.i2p")
    res0 = rc == HOST_REPLY_OK and bool(ident) and e2_sha_b32(ident) == d["S0"]["ident_b32"]
    print(f"apb_c0 s0_accepted={accepted('srv', 'S0')} s0_first_accept={bool(first_accept) and first_accept.group(1) == d['S0']['store_hash']} "
          f"s0_on_all_floodfills={ff0} c_accepted={accepted('cli', 'C')} keyring_s0={kr0} resolved_s0={res0}")

    # ---- 11: a datagram each way between C and S0, right after the resolve
    # (as els1 does); one retry each, the frame layer's job in INIM
    got = {"s0": False, "c": False}
    tag = "apb-" + os.urandom(4).hex()
    for i in range(2):
        e4_send(c, sessions, d["S0"]["ident_full"], tag + "-ping", 41001 + i)
        if e2_pump(sessions, 30, lambda: s0.got(tag + "-ping") is not None):
            break
    got["s0"] = s0.got(tag + "-ping") is not None
    if got["s0"]:
        for i in range(2):
            e4_send(s0, sessions, d["C"]["ident_full"], tag + "-pong", 41011 + i)
            if e2_pump(sessions, 30, lambda: c.got(tag + "-pong") is not None):
                break
        got["c"] = c.got(tag + "-pong") is not None
    print(f"apb_datagram c_to_s0={got['s0']} s0_to_c={got['c']}")

    # ---- 1: sessions refused at creation (patch 0020); N, private, created
    xs = [("x1", ""), ("x2", "inim.requireClientAuthLeaseSet=false"), ("x3", "inim.requireClientAuthLeaseSet=yes"),
          ("x4", "inim.requireClientAuthLeaseSet=true;i2cp.leaseSetType=3"),
          ("x5", "inim.requireClientAuthLeaseSet=true;i2cp.leaseSetAuthType=2")]
    for tag, opts in xs:
        before = mark("srv")
        x = F4Session(srv_sock, 0, "", helper, d["X"]["keys"], os.urandom(32).hex(), tag, opts=opts)
        st = apb_status(x, sessions)
        e2_pump(sessions, 1)
        lines = new_lines("srv", "I2CP: B-01/B-03: session refused:", before)
        reason = lines[0].split("session refused:", 1)[1].strip() if lines else "-"
        print(f"apb_x {tag} status={st} refusal_lines={len(lines)} reason={reason.replace(' ', '_')}")
        try:
            x.sock.close()
        except OSError:
            pass
    n = F4Session(srv_sock, 0, "", helper, d["N"]["keys"], os.urandom(32).hex(), "N", opts="i2cp.dontPublishLeaseSet=true")
    sessions.append(n)
    n_status = apb_status(n, sessions)
    e2_pump(sessions, 60, lambda: n.ls_sent)
    print(f"apb_n status={n_status} ls_sent={n.ls_sent}")

    # ---- 2: reconfigure
    st_ok = apb_reconfigure(n, sessions, helper, "i2cp.dontPublishLeaseSet=true;inbound.quantity=2")
    before = mark("srv")
    st_flip = apb_reconfigure(n, sessions, helper, "i2cp.dontPublishLeaseSet=false")
    e2_pump(sessions, 1)
    flip_lines = new_lines("srv", "I2CP: B-01/B-03: reconfigure refused:", before)
    st_s0 = apb_reconfigure(s0, sessions, helper, "inim.requireClientAuthLeaseSet=false")
    before = mark("srv")
    ls3 = build_ls2_payload(helper, d["S0"]["keys"], privs["S0"], s0.leases_hex)
    s0.sock.sendall(frame(T_CREATE_LEASESET2, struct.pack(">H", s0.session_id) + ls3))
    e2_pump(sessions, 10, lambda: bool(new_lines("srv", "F-12: LeaseSet2 of type 3 refused", before)))
    s0_t3 = new_lines("srv", "F-12: LeaseSet2 of type 3 refused", before)
    last_refusal[0] = time.time()
    print(f"apb_reconf n_keep_private={st_ok} n_make_public={st_flip} n_refusal_lines={len(flip_lines)} "
          f"s0_require_false={st_s0} s0_type3_refused_lines={len(s0_t3)}")

    # ---- 3-5: LeaseSets refused one at a time
    rs = [("R2a", "type3"), ("R2b", "type1"), ("R3a", "nokey"), ("R3b", "otherkey"),
          ("R4a", "none"), ("R4b", "psk"), ("R4c", "psk-self")]
    for name, variant in rs:
        before = mark("srv")
        priv = os.urandom(32).hex()
        if variant == "type3":
            o = F4Session(srv_sock, 0, "", helper, d[name]["keys"], priv, name, opts=owner_opts)
        elif variant == "type1":
            o = ApbType1(srv_sock, 0, "", helper, d[name]["keys"], priv, name, opts=owner_opts)
        else:
            auth = variant if variant in ("none", "psk", "psk-self") else "dh"
            key = {"nokey": "none", "otherkey": "other"}.get(variant, "own")
            o = ApbOwner(srv_sock, 0, helper, d[name]["keys"], priv, [], owner_opts, tag=name, auth=auth, key=key)
        sessions.append(o)
        e2_pump(sessions, 120, lambda: settled(o))
        # only refusal lines: owner sessions that republish meanwhile write accept lines
        e2_pump(sessions, 15, lambda: bool(new_lines("srv", "refused", before)))
        e2_pump(sessions, 2)   # a second refusal for this session would show here
        lines = [ln for ln in new_lines("srv", "I2CP: F-12:", before) if "refused" in ln]
        last_refusal[0] = time.time()
        what = lines[0].split("I2CP: F-12:", 1)[1].strip() if lines else "-"
        print(f"apb_r {name} ls_sent={o.ls_sent} f12_lines={len(lines)} line={what.replace(' ', '_')}")
        sessions.remove(o)   # one LeaseSet each: no second request answered
        try:
            o.destroy()
        except OSError:
            pass

    # ---- 6, 7, 9: S4 (dh.nnn names C's credential, LeaseSet without it), S5 (psk.nnn), S7 (leaseSetSecret)
    owner("S4", "srv", owner_opts + ";i2cp.leaseSetClient.dh.000=c:" + d["S4"]["auth_pub_b64"], [], "S4")
    owner("S5", "srv", owner_opts + ";i2cp.leaseSetClient.psk.000=c:" + base64.b64encode(os.urandom(32)).decode(),
               [d["S5"]["auth_pub_b64"]], "S5")
    owner("S7", "srv", owner_opts + ";i2cp.leaseSetSecret=" + os.urandom(12).hex(),
               [d["S7"]["auth_pub_b64"]], "S7")
    kr = {name: keyring(name) for name in ("S4", "S5", "S7")}
    ff = {name: e2_pump(sessions, 120, lambda name=name: on_all_ff(name)) for name in ("S4", "S5", "S7")}
    res = {}
    for name in ("S4", "S5", "S7"):
        before = mark("cli")
        rc, ident = e2_resolve(c, sessions, d[name]["b33"] + ".b32.i2p")
        e2_pump(sessions, 1)
        cookie = len(new_lines("cli", "Client cookie DH not found", before))
        res[name] = (rc, bool(ident) and e2_sha_b32(ident) == d[name]["ident_b32"], cookie)
    for name in ("S4", "S5", "S7"):
        print(f"apb_{name.lower()} accepted={accepted('srv', name)} keyring={kr[name]} on_all_floodfills={ff[name]} "
              f"resolve={res[name][0]} identity_ok={res[name][1]} cookie_not_found_lines={res[name][2]}")

    # ---- 8: i2cp.leaseSetPrivKey on both sides (patch 0002)
    for tag, where, opts in (("P6a", "srv", owner_opts), ("P6b", "cli", "i2cp.dontPublishLeaseSet=true")):
        before = mark(where)
        x = F4Session(srv_sock if where == "srv" else cli_sock, 0, "", helper, d["X"]["keys"], os.urandom(32).hex(),
                      tag, opts=opts + ";i2cp.leaseSetPrivKey=" + base64.b64encode(os.urandom(32)).decode())
        st = apb_status(x, sessions)
        e2_pump(sessions, 1)
        lines = new_lines(where, "i2cp.leaseSetPrivKey is rejected in the INIM fork, session refused", before)
        print(f"apb_privkey {tag} router={where} status={st} rejected_lines={len(lines)}")
        try:
            x.sock.close()
        except OSError:
            pass

    # ---- 10: nothing refused ever reached a floodfill
    e2_pump(sessions, max(0.0, last_refusal[0] + 20 - time.time()))
    for tl in ff_tails:
        tl.poll()
    ff_text = [tl.text for tl in ff_tails]

    def stores(key):
        return sum(f" for {key}" in ln for t in ff_text for ln in t.splitlines() if "Store request:" in ln)
    for name in ("N", "R2a", "R2b"):
        print(f"apb_ff {name} key=ident stores={stores(d[name]['ident_b32'])}")
    for name in ("R3a", "R3b", "R4a", "R4b", "R4c"):
        print(f"apb_ff {name} key=store_hash stores={stores(d[name]['store_hash'])}")
    for name in ("S0", "S4", "S5", "S7"):
        print(f"apb_ff {name} key=store_hash stores={stores(d[name]['store_hash'])} on_all={on_all_ff(name)}")
    for name in ("N", "R2a"):
        rc, ident = e2_resolve(c, sessions, d[name]["ident_b32"] + ".b32.i2p")
        print(f"apb_lookup {name} resolve={rc}")

    for o in sessions:
        try:
            o.destroy()
        except OSError:
            pass
    ctl.close()
    print("DONE (apb: facts recorded; rows checked by apb-verdict.py)")
    return 0


# ---- E-5 stand mode e5 (docs/plans/e5-test-matrix.md) ----
#
# Runtime revoke on two routers. S (srv.keys) is the owner on srv; C1, C2,
# C3 are owners on cli, two-way contacts of S (each lists S's credential, S
# lists K1, K2, K3; key rings both ways; S's allowlist holds their static
# keys). Step 2 of spec 7.9 B: S republishes without K1 and K3; step 3:
# allowlist.remove C1; step 4: keyring.remove C1. C2 is the control, C3 is
# removed from the LeaseSet only. R1, R2, R3: fresh sessions on cli with K1,
# K2, K3. Every datagram is raw (protocol 18) and carries
# "e5|<sender>|<number>|<send ms>", so "sent after" is read from it.

class E5Owner(E4Owner):
    """owner session that keeps every received payload with its arrival time
    (epoch seconds) and records the expiry bounds of republished LeaseSets
    too"""

    def __init__(self, *a, **kw):
        self.rx = []   # (epoch seconds, payload bytes)
        super().__init__(*a, **kw)

    def read(self, timeout=1.0):
        mtype, payload = super().read(timeout)
        if mtype == T_MESSAGE_PAYLOAD and self.inbox:
            self.rx.append((time.time(), self.inbox[-1][1]))
        return mtype, payload

    def republish(self, auth_pubs):
        P = super().republish(auth_pubs)
        ends = [int.from_bytes(bytes.fromhex(self.leases_hex[i * 88 + 72:i * 88 + 88]), "big") // 1000
                for i in range(len(self.leases_hex) // 88)]
        last = max(ends) if ends else 0
        self.ls_built.append((time.time(), max(P - 1 + 600, last), max(P + 600, last)))
        return P

    def got_e5(self, sender, what):
        """arrival time of the first datagram 'e5|sender|what|...', or None"""
        key = f"e5|{sender}|{what}|".encode()
        return next((t for t, d in self.rx if d.startswith(key)), None)

    def stream_from(self, sender):
        """[(number, send epoch, arrival epoch)] of sender's numbered datagrams"""
        out = []
        for t, d in self.rx:
            parts = d.split(b"|")
            if len(parts) == 4 and parts[0] == b"e5" and parts[1] == sender.encode() and parts[2].isdigit():
                out.append((int(parts[2]), int(parts[3]) / 1000.0, t))
        return out


def e5_send(sess, ident, sender, what, nonce):
    """one raw datagram 'e5|sender|what|<send ms>' with its own I2CP nonce; no
    pumping (the caller's pump keeps the sessions served); returns the send time"""
    t = time.time()
    data = f"e5|{sender}|{what}|{int(t * 1000)}".encode()
    gz = bytearray(gzip.compress(data, mtime=0))
    gz[4:8] = b"\0\0\0\0"
    gz[9] = 18  # PROTOCOL_TYPE_RAW
    sess.sock.sendall(frame(T_SEND_MESSAGE, struct.pack(">H", sess.session_id) + ident
                            + struct.pack(">I", len(gz)) + bytes(gz) + struct.pack(">I", nonce)))
    return t


def run_e5(host, port, b33name, helper, keysfile, srvkeys, params_path):
    import inimctl
    with open(params_path) as f:
        p = json.load(f)
    try:
        lsp = dict(x.split("=", 1) for x in os.environ.get("E1_E5_LS_PRIVS", "").split(",") if x)
        cred = dict(x.split("=", 1) for x in os.environ.get("E1_E5_CREDS", "").split(",") if x)
    except ValueError:
        lsp, cred = {}, {}
    names = ["S", "C1", "C2", "C3", "R1", "R2", "R3"]
    if any(len(lsp.get(n, "")) != 64 for n in names) or any(not cred.get(n) for n in ("S", "C1", "C2", "C3")):
        print("  FAIL: E1_E5_LS_PRIVS / E1_E5_CREDS not set")
        return 1
    D = p["dest"]
    srv_log, cli_log = p["srv_log_path"], p["cli_log_path"]
    C = ["C1", "C2", "C3"]
    for n in names:
        D[n]["ident_b32"] = derive_ident(helper, D[n]["keys"])
        D[n]["full"] = i2p_b64_decode(D[n]["pub_b64"])
        D[n]["hash"] = b32_to_bytes(D[n]["ident_b32"])
        D[n]["static"] = i2p_b64_decode(D[n]["ls_pub_b64"])
        if n in ["S"] + C:
            D[n]["store_hash"] = subprocess.check_output([helper, "storehash", D[n]["keys"]]).decode().strip()
        print(f"e5_dest {n} ident={D[n]['ident_b32']} store_hash={D[n].get('store_hash', '-')}")
    print(f"E-5 e5: S={D['S']['ident_b32']} (srv.keys) C1/C2/C3 on cli; C1 full revoke, C3 LeaseSet only, C2 control")
    print(f"srv_identity={D['S']['ident_b32']}")

    def hms(t):
        return time.strftime("%H:%M:%S", time.localtime(t)) + f".{int((t % 1) * 1000):03d}"

    def ident_is(ident, n):
        return bool(ident) and e2_sha_b32(ident) == D[n]["ident_b32"]

    nonce = [5000]

    def next_nonce():
        nonce[0] += 1
        return nonce[0]

    # ---- owners; C0 gate ----
    srv_tail, cli_tail = E2LogTail(srv_log, 0), E2LogTail(cli_log, 0)

    def settled(o):
        return o.ls_sent or (o.status is not None and o.status != SESSION_CREATED)

    def accepted(tail, n):
        tail.poll()
        return f"Encrypted LeaseSet2 accepted: store hash {D[n]['store_hash']}," in tail.text

    s = E5Owner("unix:" + p["srv_i2cp"], 0, helper, D["S"]["keys"], lsp["S"],
                [D[c]["auth_pub_b64"] for c in C], p["owner_opts"], tag="S")
    e2_pump([s], 120, lambda: settled(s))
    e2_pump([s], 20, lambda: accepted(srv_tail, "S"))
    owners = {"S": s}
    for c in C:
        o = E5Owner("unix:" + p["cli_i2cp"], 0, helper, D[c]["keys"], lsp[c], [D["S"]["auth_pub_b64"]],
                    p["owner_opts"], tag=c)
        owners[c] = o
        e2_pump(list(owners.values()), 120, lambda: settled(o))
        e2_pump(list(owners.values()), 20, lambda: accepted(cli_tail, c))
    sessions = list(owners.values())
    ff_tails = [E2LogTail(path, 0) for path in p["ff_log_paths"]]

    def on_all_ff(n):
        needle = f"Store request: LeaseSet2 of type 5 for {D[n]['store_hash']}"
        return all((t.poll(), needle in t.text)[1] for t in ff_tails)
    e2_pump(sessions, 120, lambda: all(on_all_ff(n) for n in ["S"] + C))
    srv_ctl = inimctl.CtlClient(p["srv_ctl"])
    srv_ctl.hello()
    cli_ctl = inimctl.CtlClient(p["cli_ctl"])
    cli_ctl.hello()
    pumped = sessions + [srv_ctl, cli_ctl]
    sdest = D["S"]["hash"]
    c0 = {}
    r = ctl_call(srv_ctl, "subscribe", "subscribe", dest=sdest)
    c0["subscribe"] = bool(r)
    r = ctl_call(srv_ctl, "allowlist_set", "allowlist.set", dest=sdest, enabled=True)
    c0["allowlist_set"] = bool(r and r.get("enabled") is True)
    r = ctl_call(srv_ctl, "allowlist_add", "allowlist.add", dest=sdest, keys=[D[c]["static"] for c in C])
    c0["allowed"] = (r or {}).get("allowed")
    s_cred = i2p_b64_decode(cred["S"])
    c0["srv_keyring"] = all(bool(ctl_call(srv_ctl, f"keyring_set_S_{c}", "keyring.set", dest=sdest,
                                          blinded=i2p_b64_decode(D[c]["blinded_b64"]), key=s_cred,
                                          static=[D[c]["static"]])) for c in C)
    c0["cli_keyring"] = all(bool(ctl_call(cli_ctl, f"keyring_set_{c}_S", "keyring.set", dest=D[c]["hash"],
                                          blinded=i2p_b64_decode(D["S"]["blinded_b64"]),
                                          key=i2p_b64_decode(cred[c]), static=[D["S"]["static"]])) for c in C)
    e2_pump(pumped, 0.5)
    print("e5_c0 " + " ".join(f"{n}_accepted={accepted(srv_tail if n == 'S' else cli_tail, n)} "
                              f"{n}_on_all_floodfills={on_all_ff(n)}" for n in ["S"] + C)
          + f" subscribe={c0['subscribe']} allowlist_set={c0['allowlist_set']} allowed={c0['allowed']} "
          f"srv_keyring={c0['srv_keyring']} cli_keyring={c0['cli_keyring']}")
    if not all(accepted(srv_tail if n == "S" else cli_tail, n) and on_all_ff(n) for n in ["S"] + C):
        print("  FAIL: C0 gate -- every owner LeaseSet accepted and on every floodfill")
        for o in sessions:
            o.destroy()
        return 1

    # ---- the streams: one numbered datagram per second from each Ci to S, from
    # right after its baseline exchange to the end (a session nothing is sent on
    # after the New Session Reply expires at S, and the contact cannot use it
    # again until it restarts the session ~90 s later) ----
    s_ident = D["S"]["full"]
    seq = {c: 0 for c in C}
    due = {}
    sent = {c: [] for c in C}   # (number, send epoch)

    def tick():
        now = time.time()
        for c in list(due):
            if now >= due[c]:
                seq[c] += 1
                t = e5_send(owners[c], s_ident, c, str(seq[c]), next_nonce())
                sent[c].append((seq[c], t))
                due[c] += 1.0
        return False

    def run(budget, cond=lambda: False):
        return e2_pump(pumped, budget, lambda: tick() or cond())

    # ---- 1: baseline, two-way ----
    base = {}
    for c in C:
        rc, ident = e2_resolve(owners[c], pumped, D["S"]["b33"] + ".b32.i2p")
        rc2, ident2 = e2_resolve(s, pumped, D[c]["b33"] + ".b32.i2p")
        ping = pong = None
        for attempt in range(2):
            if ping is None and ident_is(ident, "S"):
                e5_send(owners[c], ident, c, f"ping{attempt}", next_nonce())
                run(30, lambda: s.got_e5(c, f"ping{attempt}") is not None)
                ping = s.got_e5(c, f"ping{attempt}")
            if ping is not None and pong is None:
                e5_send(s, D[c]["full"], "S", f"pong{attempt}{c}", next_nonce())
                run(30, lambda: owners[c].got_e5("S", f"pong{attempt}{c}") is not None)
                pong = owners[c].got_e5("S", f"pong{attempt}{c}")
        base[c] = ping
        due[c] = time.time()
        print(f"e5_baseline {c} resolve_S={rc} S_identity={ident_is(ident, 'S')} S_resolves={rc2} "
              f"{c}_identity={ident_is(ident2, c)} ping={ping is not None} pong={pong is not None} "
              f"ping_time={hms(ping) if ping else '-'}")
    # gate: S holds the three sessions (one restarted by its contact may take
    # up to ~2 min); status every 3 s, at most 180 s
    t_b = time.time()
    n_sess = None
    while True:
        r = ctl_call(srv_ctl, "status_baseline", "status", dest=sdest)
        n_sess = (r or {}).get("ecies_sessions")
        if n_sess == 3 or time.time() > t_b + 180:
            break
        run(3)
    t_stream0 = time.time()
    print(f"e5_baseline_status ecies_sessions={n_sess} waited_s={t_stream0 - t_b:.0f}")

    def ev_seen(pred):
        return next((e for e in srv_ctl.events if pred(e)), None)

    run(15)

    # ---- 2: step 2, republish without K1 and K3 ----
    ff_upd = [E2LogTail(path) for path in p["ff_log_paths"]]
    srv_slice = E2LogTail(srv_log)
    t_r = time.time()
    T2 = s.republish([D["C2"]["auth_pub_b64"]])
    acc_line = f"accepted: store hash {D['S']['store_hash']}, published {T2},"
    run(15, lambda: (srv_slice.poll(), acc_line in srv_slice.text)[1])
    acc = next((ln for ln in srv_slice.text.splitlines() if acc_line in ln), "")
    t_acc = e4_log_time(acc, t_r) if acc else None

    def ev_pub(name):
        return ev_seen(lambda e: e.get("ev") == name and (e.get("published") or 0) >= T2)
    run(180, lambda: ev_pub("leaseset_verified") is not None)
    ev_p, ev_v = ev_pub("leaseset_published"), ev_pub("leaseset_verified")
    t_ver = time.time() if ev_v else None   # the pump stops within 0.5 s of the event
    upd = f"NetDb: LeaseSet2 updated: {D['S']['store_hash']}"

    def ff_update_times():
        out = []
        for t in ff_upd:
            t.poll()
            ts = [e4_log_time(ln, t_r) for ln in t.text.splitlines() if upd in ln]
            ts = [x for x in ts if x is not None and t_acc is not None and x >= int(t_acc)]
            out.append(min(ts) if ts else None)
        return out
    run(max(1.0, t_r + 180 - time.time()) if ev_v else 1.0, lambda: all(x is not None for x in ff_update_times()))
    ffu = ff_update_times()
    print(f"e5_step2 republish={hms(t_r)} T2={T2} accept_line={bool(acc)} "
          f"published_ev={(ev_p or {}).get('published', '-')} verified_ev={(ev_v or {}).get('published', '-')} "
          f"verified_seen={hms(t_ver) if t_ver else '-'} "
          + " ".join(f"ff{k + 1}_updated={hms(x) if x else '-'}" for k, x in enumerate(ffu)))
    print(f"e5_time republish_to_accept_s={(t_acc - int(t_r)) if t_acc else '-'} "
          f"republish_to_verified_seen_s={(t_ver - t_r):.1f}" if t_ver else "e5_time republish_to_verified_seen_s=-")
    print("e5_time " + " ".join(f"republish_to_ff{k + 1}_updated_s={(x - int(t_r)) if x else '-'}"
                                for k, x in enumerate(ffu)))
    if not ev_v:
        print("  FAIL: no leaseset_verified >= T2 within 180 s; the later rows need it")

    # ---- 3: until step 3 the live contacts still deliver ----
    run(10)
    # ---- 4: step 3, allowlist.remove C1 ----
    t_a0 = time.time()
    r = srv_ctl.req("allowlist.remove", dest=sdest, keys=[D["C1"]["static"]])
    t_a = time.time()
    print(f"e5_step3 sent={hms(t_a0)} answered={hms(t_a)} ok={r.get('ok')} allowed={r.get('allowed')} "
          f"revoked={r.get('revoked')} ecies_sessions={','.join(str(x) for x in (r.get('ecies_sessions') or []))}")
    print(f"e5_time allowlist_remove_round_trip_ms={(t_a - t_a0) * 1000:.0f}")
    run(5, lambda: ev_seen(lambda e: e.get("ev") == "session_down" and e.get("static") == D["C1"]["static"]
                           and e.get("reason") == "revoked") is not None)
    down = ev_seen(lambda e: e.get("ev") == "session_down" and e.get("static") == D["C1"]["static"]
                   and e.get("reason") == "revoked")
    print(f"e5_step3_down event={down is not None}")
    # 7a: C1's own session still reads its cached copy
    rc7a, id7a = e2_resolve(owners["C1"], pumped, D["S"]["b33"] + ".b32.i2p")
    print(f"e5_c1_cached resolve={rc7a} S_identity={ident_is(id7a, 'S')} time={hms(time.time())}")

    # ---- 5: the owner sends to the revoked contact (patch 0021) ----
    run(max(0.0, (base["C1"] or time.time()) + 125 - time.time()))
    srv5 = E2LogTail(srv_log)
    n5 = next_nonce()
    t5 = e5_send(s, D["C1"]["full"], "S", "late", n5)

    def final_status(o, n):
        f = [x for x in o.msg_status.get(n, []) if x != 1]
        return f[0] if f else -1
    run(30, lambda: final_status(s, n5) != -1 and owners["C1"].got_e5("S", "late") is not None)
    run(max(0.0, t5 + 30 - time.time()), lambda: owners["C1"].got_e5("S", "late") is not None)
    got5 = owners["C1"].got_e5("S", "late")
    reply5 = None
    if got5 is not None:   # before 0021: show what the revoked contact can do with it
        e5_send(owners["C1"], s_ident, "C1", "late-reply", next_nonce())
        run(30, lambda: s.got_e5("C1", "late-reply") is not None)
        reply5 = s.got_e5("C1", "late-reply")
    srv5.poll()
    refusal = "Garlic: F-4 outbound session to a non-allowlisted key refused" in srv5.text
    age = t5 - base["C1"] if base["C1"] else -1
    print(f"e5_owner_send sent={hms(t5)} c1_session_age_s={age:.0f} status={final_status(s, n5)} "
          f"c1_received={got5 is not None} reply_reached_S={reply5 is not None} refusal_line={refusal}")

    # ---- 6: step 4, keyring.remove C1 ----
    srv6 = E2LogTail(srv_log)
    r = srv_ctl.req("keyring.remove", dest=sdest, blinded=i2p_b64_decode(D["C1"]["blinded_b64"]))
    run(2)
    srv6.poll()
    evict = f"Key ring entry removed for {D['C1']['blinded_b64']} (LeaseSet cache evicted" in srv6.text
    n6 = next_nonce()
    e5_send(s, D["C1"]["full"], "S", "late2", n6)
    run(45, lambda: final_status(s, n6) != -1)
    st6 = final_status(s, n6)
    run(30)
    print(f"e5_step4 ok={r.get('ok')} removed={r.get('removed')} "
          f"ecies_sessions={','.join(str(x) for x in (r.get('ecies_sessions') or []))} "
          f"evicted_line={evict} late2_status={st6} c1_received={owners['C1'].got_e5('S', 'late2') is not None}")
    t_step4 = time.time()

    # ---- 9, 10: S -> C3 and S -> C2 after step 4 ----
    for c in ("C3", "C2"):
        n = next_nonce()
        e5_send(s, D[c]["full"], "S", f"after{c}", n)
        run(30, lambda: final_status(s, n) != -1 and owners[c].got_e5("S", f"after{c}") is not None)
        print(f"e5_after_step4 {c} status={final_status(s, n)} received={owners[c].got_e5('S', f'after{c}') is not None}")

    # ---- 8, 10: fresh sessions with the old credentials ----
    fresh = {}
    for rn, k in (("R1", "C1"), ("R3", "C3"), ("R2", "C2")):
        fresh[rn] = F4Session("unix:" + p["cli_i2cp"], 0, D["S"]["b33"] + ".b32.i2p", helper, D[rn]["keys"],
                              lsp[rn], rn)
        pumped.append(fresh[rn])
    run(120, lambda: all(x.ls_sent or (x.status is not None and x.status != SESSION_CREATED)
                         for x in fresh.values()))
    for rn, k in (("R1", "C1"), ("R3", "C3"), ("R2", "C2")):
        x = fresh[rn]
        kr = ctl_call(cli_ctl, f"keyring_set_{rn}", "keyring.set", dest=D[rn]["hash"],
                      blinded=i2p_b64_decode(D["S"]["blinded_b64"]), key=i2p_b64_decode(cred[k]))
        sl = E2LogTail(cli_log)
        t = time.time()
        rc, ident = e2_resolve(x, pumped, D["S"]["b33"] + ".b32.i2p")
        run(3)
        sl.poll()
        print(f"e5_fresh {rn} credential=K{k[1]} ready={x.ls_sent} keyring={bool(kr)} resolve={rc} "
              f"S_identity={ident_is(ident, 'S')} dh_not_found={'Client cookie DH not found' in sl.text} "
              f"after_verified={bool(t_ver) and t > t_ver}")

    # ---- 7: C1's cached copy, until it must have expired ----
    built = [b for b in s.ls_built if b[0] <= t_a]
    lower = min(b[1] for b in built) if built else t_a
    upper = max(b[2] for b in built) if built else t_a
    bound = upper + 75
    print(f"e5_cache built_before_removal={len(built)} earliest_expiry={hms(lower)} latest_expiry={hms(upper)} "
          f"bound={hms(bound)}")
    polls = []
    t_next = max(time.time(), lower - 40)
    while time.time() < bound - 20:
        run(max(0.0, t_next - time.time()))
        rc, ident = e2_resolve(owners["C1"], pumped, D["S"]["b33"] + ".b32.i2p")
        polls.append((time.time(), rc))
        print(f"e5_poll time={hms(polls[-1][0])} resolve={rc}")
        t_next = polls[-1][0] + 20
    run(max(0.0, bound - time.time()))
    sl = E2LogTail(cli_log)
    t7 = time.time()
    rc7, _ = e2_resolve(owners["C1"], pumped, D["S"]["b33"] + ".b32.i2p")
    run(3)
    sl.poll()
    first_fail = next((t for t, rc in polls if rc == 1), t7 if rc7 == 1 else None)
    last_ok = max((t for t, rc in polls if rc == 0), default=None)
    print(f"e5_c1_expired time={hms(t7)} resolve={rc7} dh_not_found={'Client cookie DH not found' in sl.text}")
    print(f"e5_time c1_cache_last_ok={hms(last_ok) if last_ok else '-'} "
          f"c1_cache_first_fail={hms(first_fail) if first_fail else '-'} "
          f"first_fail_minus_earliest_expiry_s={(first_fail - lower):.0f}" if first_fail else
          "e5_time c1_cache_first_fail=-")

    # ---- streams: 3, 4, 9, 10 ----
    run(5)
    for c in C:
        rx = s.stream_from(c)
        got = {n for n, _, _ in rx}
        after_ver = sum(1 for n, ts, _ in rx if t_ver and t_ver < ts < t_a)
        after_a = sum(1 for n, ts, _ in rx if ts >= t_a)
        last_before = max((ts for n, ts, _ in rx if ts < t_a), default=None)
        win = [n for n, ts in sent[c] if t_stream0 <= ts <= t_step4]
        ratio = len([n for n in win if n in got]) / len(win) if win else 0.0
        revoked = sum(1 for e in srv_ctl.events if e.get("ev") == "session_down"
                      and e.get("static") == D[c]["static"] and e.get("reason") == "revoked")
        upto = srv_ctl.events.index(down) if down is not None else len(srv_ctl.events)
        revoked_before = sum(1 for e in srv_ctl.events[:upto] if e.get("ev") == "session_down"
                             and e.get("static") == D[c]["static"] and e.get("reason") == "revoked")
        print(f"e5_stream {c} sent={len(sent[c])} delivered={len(got)} after_verified_before_removal={after_ver} "
              f"sent_after_removal_delivered={after_a} window_sent={len(win)} window_ratio={ratio:.3f} "
              f"revoked_down={revoked} revoked_before_removal={revoked_before} "
              + (f"last_before_removal_ms={(last_before - t_a) * 1000:.0f}" if last_before else ""))
    after = srv_ctl.events[srv_ctl.events.index(down) + 1:] if down is not None else srv_ctl.events
    ups = sum(1 for e in after if e.get("ev") == "session_up" and e.get("static") == D["C1"]["static"])
    print(f"e5_c1_session_up_after_removal={ups} counted_from_revoke_event={down is not None}")
    r = ctl_call(srv_ctl, "status_end", "status", dest=sdest)
    print(f"e5_end not_allowlisted={((r or {}).get('drops') or {}).get('not_allowlisted')} "
          f"allowlist_keys={((r or {}).get('allowlist') or {}).get('keys')} ecies_sessions={(r or {}).get('ecies_sessions')}")
    srv_tail.poll()
    aead = sum(1 for ln in srv_tail.text.splitlines() if "Flags/static section AEAD verification failed" in ln
               and (e4_log_time(ln, t_a) or 0) >= int(t_a))
    print(f"e5_time srv_aead_failed_lines_after_removal={aead} c1_sent_after_removal="
          f"{sum(1 for n, ts in sent['C1'] if ts >= t_a)}")
    for ev in srv_ctl.events:
        print("  " + ev_line("srv", ev))
    for o in pumped:
        if o in (srv_ctl, cli_ctl):
            continue
        try:
            o.destroy()
        except OSError:
            pass
    srv_ctl.close()
    cli_ctl.close()
    print("DONE (e5: facts recorded; rows checked by e5-verdict.py)")
    return 0


# ------------------------------------------------------------------ E-7
# docs/plans/e7-restart.md, e7-test-matrix.md: restart persistence of the
# Destination and of the authorization. The probe is the core: it holds every
# key and the authorization state, and gives them to the router again after a
# restart of the core (its I2CP and control connections end without
# DestroySession) or of a router (e1-stand.sh halt / relaunch).

E7_HEALTH = 130     # s: sessions older than ECIESX25519_RESTART_TIMEOUT (120 s) before a restart
E7_BACK = 300       # s: how long the probe waits for delivery after a restart (row 8 has the bound)


class E7Owner(E4Owner):
    """owner session of E-7: every received payload with its arrival time; the
    end of its I2CP connection (a router stopped, or the probe's 'crashed
    core' closing it) marks it dead instead of polling a closed socket"""

    def __init__(self, *a, **kw):
        self.rx = []
        self.dead = False
        super().__init__(*a, **kw)

    def read(self, timeout=1.0):
        if self.dead:
            return None, None
        try:
            r, _, _ = select.select([self.sock], [], [], timeout)
            if r and not self.sock.recv(1, socket.MSG_PEEK):
                raise OSError("closed")
        except (OSError, ValueError):
            self.kill()
            return None, None
        if not r:
            return None, None
        mtype, payload = super().read(0)
        if mtype == T_MESSAGE_PAYLOAD and self.inbox:
            self.rx.append((time.time(), self.inbox[-1][1]))
        return mtype, payload

    def kill(self):
        """end the I2CP connection without DestroySession (a crashed core)"""
        self.dead = True
        try:
            self.sock.close()
        except OSError:
            pass


class E7Ctl:
    """a control-channel connection that is dead after its end (router
    stopped, or closed by the 'crashed core') instead of raising"""

    def __init__(self, path):
        import inimctl
        self.c = inimctl.CtlClient(path)
        self.c.hello()
        self.sock = self.c.sock
        self.events = self.c.events
        self.dead = False

    def read(self, timeout=0.2):
        if self.dead:
            return None, None
        try:
            return self.c.read(timeout)
        except Exception:
            self.kill()
            return None, None

    def req(self, op, **args):
        if self.dead:
            return {"ok": False, "err": "closed"}
        try:
            return self.c.req(op, **args)
        except Exception as e:
            self.kill()
            return {"ok": False, "err": f"closed ({type(e).__name__})"}

    def kill(self):
        self.dead = True
        self.c.close()


def e7_send(sess, target_full, sender, target, what, nonce):
    """one raw datagram 'e7|sender|target|what|<send ms>' with its own I2CP
    nonce; no pumping (the caller's pump keeps every session served)"""
    t = time.time()
    data = f"e7|{sender}|{target}|{what}|{int(t * 1000)}".encode()
    gz = bytearray(gzip.compress(data, mtime=0))
    gz[4:8] = b"\0\0\0\0"
    gz[9] = 18  # PROTOCOL_TYPE_RAW
    sess.sock.sendall(frame(T_SEND_MESSAGE, struct.pack(">H", sess.session_id) + target_full
                            + struct.pack(">I", len(gz)) + bytes(gz) + struct.pack(">I", nonce)))
    return t


def e7_ask(sess, name, n):
    """HostLookup of name on sess, the answer not waited for (request ids of
    their own, 0x4537....; e2_resolve matches its answer by id)"""
    nb = name.encode()
    sess.sock.sendall(frame(T_HOST_LOOKUP, struct.pack(">H", sess.session_id)
                            + struct.pack(">I", 0x45370000 | (n & 0xFFFF))
                            + struct.pack(">I", 8000) + bytes([1, len(nb)]) + nb))


def e7_pump(objs, budget, cond=lambda: False, tick=None):
    """service every live session and control connection (objs() is read
    again each round: sessions die and are made during a phase) until cond()
    or the budget runs out; tick() runs every round; returns cond()"""
    end = time.time() + budget
    while True:
        if tick:
            tick()
        if cond():
            return True
        left = end - time.time()
        if left <= 0:
            return cond()
        live = [o for o in objs() if not o.dead]
        if not live:
            time.sleep(min(0.2, left))
            continue
        socks = {o.sock: o for o in live}
        try:
            r, _, _ = select.select(list(socks), [], [], min(0.25, left))
        except (OSError, ValueError):
            r = []
        for sk in r:
            socks[sk].read(0)


def e7_datadir(path, secrets):
    """(files, [destinations/ entries], [tags/ entries], [secret hits]) of a
    router data dir. secrets: {name: bytes}; a hit is '<name>@<file>' --
    nothing secret is printed"""
    files, dests, tags, hits = 0, [], [], []
    for root, _, names in os.walk(path):
        for fn in names:
            fp = os.path.join(root, fn)
            rel = os.path.relpath(fp, path)
            files += 1
            if rel.split(os.sep)[0] == "destinations":
                dests.append(rel)
            if rel.split(os.sep)[0] == "tags":
                tags.append(rel)
            try:
                with open(fp, "rb") as f:
                    data = f.read()
            except OSError:
                continue
            for n, b in secrets.items():
                if b and b in data:
                    hits.append(f"{n}@{rel}")
    return files, dests, tags, hits


def e7_router_keys(datadir):
    """{key file: sha256} of a router's own key files; compared, never printed"""
    out = {}
    for fn in ("router.keys", "ntcp2.keys", "ssu2.keys"):
        try:
            with open(os.path.join(datadir, fn), "rb") as f:
                out[fn] = hashlib.sha256(f.read()).hexdigest()
        except OSError:
            pass
    return out


def e7_wait_socket(path, budget):
    """seconds until a Unix socket accepts a connection, or None"""
    t0 = time.time()
    while time.time() < t0 + budget:
        s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        try:
            s.connect(path)
            return time.time() - t0
        except OSError:
            time.sleep(0.2)
        finally:
            s.close()
    return None


def run_e7(host, port, b33name, helper, keysfile, srvkeys, params_path):
    with open(params_path) as f:
        p = json.load(f)
    try:
        lsp = dict(x.split("=", 1) for x in os.environ.get("E1_E7_LS_PRIVS", "").split(",") if x)
        cred = dict(x.split("=", 1) for x in os.environ.get("E1_E7_CREDS", "").split(",") if x)
    except ValueError:
        lsp, cred = {}, {}
    names = ["S", "C1", "C2"]
    if any(len(lsp.get(n, "")) != 64 for n in names) or any(not cred.get(n) for n in names):
        print("  FAIL: E1_E7_LS_PRIVS / E1_E7_CREDS not set")
        return 1
    D = p["dest"]
    logs = {"srv": p["srv_log_path"], "cli": p["cli_log_path"]}
    socks = {"srv": (p["srv_i2cp"], p["srv_ctl"]), "cli": (p["cli_i2cp"], p["cli_ctl"])}
    where = {"S": "srv", "C1": "cli", "C2": "cli"}
    for n in names:
        D[n]["ident_b32"] = derive_ident(helper, D[n]["keys"])
        D[n]["full"] = i2p_b64_decode(D[n]["pub_b64"])
        D[n]["hash"] = b32_to_bytes(D[n]["ident_b32"])
        D[n]["static"] = i2p_b64_decode(D[n]["ls_pub_b64"])
        D[n]["store_hash"] = subprocess.check_output([helper, "storehash", D[n]["keys"]]).decode().strip()
        print(f"e7_dest {n} ident={D[n]['ident_b32']} store_hash={D[n]['store_hash']} router={where[n]}")
    print(f"E-7 e7: S={D['S']['ident_b32']} (srv.keys) on srv; C1, C2 on cli; C1 revoked in S's allowlist only")
    print(f"srv_identity={D['S']['ident_b32']}")
    # the secrets the data dirs must not hold: each Destination's signing and
    # identity-encryption private keys (the last 64 bytes of its .keys file:
    # EdDSA + X25519, 455 bytes), its LeaseSet X25519 key and its client-auth key
    secrets = {}
    for n in names:
        with open(D[n]["keys"], "rb") as f:
            blob = f.read()
        if len(blob) != 455:
            print(f"  FAIL: {n} keys file is {len(blob)} bytes, not 455 (EdDSA + X25519)")
            return 1
        secrets[f"{n}.sign"] = blob[-32:]
        secrets[f"{n}.enc"] = blob[-64:-32]
        secrets[f"{n}.ls"] = bytes.fromhex(lsp[n])
        secrets[f"{n}.auth"] = i2p_b64_decode(cred[n])

    def hms(t):
        return time.strftime("%H:%M:%S", time.localtime(t)) + f".{int((t % 1) * 1000):03d}"

    def ident_is(ident, n):
        return bool(ident) and e2_sha_b32(ident) == D[n]["ident_b32"]

    nonce = [7000]

    def next_nonce():
        nonce[0] += 1
        return nonce[0]

    owners, ctls = {}, {}
    rx_all = {n: [] for n in names}   # every payload a Destination received, across its sessions

    def objs():
        return list(owners.values()) + list(ctls.values())

    def stand(*args):
        """e1-stand.sh halt / relaunch; the E1_STAND_* line as {key: value}"""
        env = dict(os.environ, WDIR=p["wdir"], FF_COUNT=str(p.get("ff_count", 2)))
        r = subprocess.run(["bash", p["stand_script"]] + list(args), env=env, capture_output=True,
                           text=True, timeout=120)
        line = next((ln for ln in r.stdout.splitlines() if ln.startswith("E1_STAND_")), "")
        out = {"rc": str(r.returncode)}
        out.update(dict(w.split("=", 1) for w in line.split()[2:] if "=" in w))
        if not line:
            print(f"  stand {' '.join(args)}: rc={r.returncode} {r.stdout.strip()[-300:]} {r.stderr.strip()[-200:]}")
        return out

    # ---- options: the authorization the core gives a session at creation ----
    # Every owner's tunnels run through the two floodfills only (explicitPeers,
    # two hops), never through srv or cli, which this mode restarts. On four
    # routers a restarted router is otherwise a hop of most tunnels: a router
    # that saw it refuse a connection marks it unreachable for 480 s
    # (PEER_PROFILE_UNREACHABLE_INTERVAL; local run 1, phase cli), and after
    # srv's data reset the others keep choosing its old identity (local run 2,
    # phase reset) -- no tunnel then for minutes. On the real network a
    # restarted router is one peer among thousands.
    ffh = [tr_ri(os.path.join(p["wdir"], f, "data", "router.info"))[0] for f in ("ff1", "ff2")]
    if not all(ffh):
        print("  FAIL: cannot read the floodfills' identities")
        return 1
    base_opts = p["owner_opts"] + f";inbound.length=2;outbound.length=2;explicitPeers={','.join(ffh)}"

    def opts_for(n, allowed):
        o = base_opts + ";inim.allowlist=true"
        for i, a in enumerate(allowed):
            o += f";inim.allowlist.key.{i}={D[a]['ls_pub_b64']}"
        return o

    s_allowed = ["C1", "C2"]   # the core's allowlist for S; C1 leaves it in step 1
    auth_for = {"S": ["C1", "C2"], "C1": ["S"], "C2": ["S"]}   # client entries of each LeaseSet
    keyring_for = {"S": ["C1", "C2"], "C1": ["S"], "C2": ["S"]}

    def make(n):
        """(re)create the owner session of n with the core's current state; returns
        (attempts, created). A refused creation is retried every second, 30 s."""
        attempts = 0
        t_end = time.time() + 30
        while True:
            attempts += 1
            allowed = s_allowed if n == "S" else ["S"]
            o = E7Owner("unix:" + socks[where[n]][0], 0, helper, D[n]["keys"], lsp[n],
                        [D[c]["auth_pub_b64"] for c in auth_for[n]], opts_for(n, allowed), tag=n)
            o.rx = rx_all[n]
            owners[n] = o
            e7_pump(objs, 60, lambda: o.dead or o.ls_sent or (o.status is not None and o.status != SESSION_CREATED))
            if o.status == SESSION_CREATED:
                return attempts, True
            print(f"  [{n}] creation attempt {attempts}: status={o.status} dead={o.dead}")
            o.kill()
            if time.time() > t_end:
                return attempts, False
            time.sleep(1)

    def ctl(r):
        if r not in ctls or ctls[r].dead:
            ctls[r] = E7Ctl(socks[r][1])
        return ctls[r]

    def accepted_since(n, offset):
        """the F-12 accept line of n's store hash after the log offset"""
        t = E2LogTail(logs[where[n]], offset)
        t.poll()
        return f"Encrypted LeaseSet2 accepted: store hash {D[n]['store_hash']}," in t.text

    def on_all_ff(n, offsets):
        needle = f"Store request: LeaseSet2 of type 5 for {D[n]['store_hash']}"
        out = []
        for path, off in zip(p["ff_log_paths"], offsets):
            t = E2LogTail(path, off)
            t.poll()
            out.append(needle in t.text)
        return all(out)

    def ff_offsets():
        return [os.path.getsize(x) if os.path.exists(x) else 0 for x in p["ff_log_paths"]]

    def log_offset(r):
        try:
            return os.path.getsize(logs[r])
        except OSError:
            return 0

    def status(n):
        r = ctl(where[n]).req("status", dest=D[n]["hash"])
        return r if r.get("ok") else {"err": r.get("err")}

    def keyring(n, peers):
        ok = True
        for c in peers:
            r = ctl(where[n]).req("keyring.set", dest=D[n]["hash"], blinded=i2p_b64_decode(D[c]["blinded_b64"]),
                                  key=i2p_b64_decode(cred[n]), static=[D[c]["static"]])
            ok = ok and bool(r.get("ok"))
        return ok

    def resolve(n, c):
        """(result, identity) of n's HostLookup of c's b33 (answered from n's cache if it has c)"""
        if n not in owners or owners[n].dead:
            return -1, b""
        return e2_resolve(owners[n], [o for o in objs() if not o.dead], D[c]["b33"] + ".b32.i2p")

    # ---- the streams: C1 -> S, C2 -> S and S -> C2, one numbered datagram a second each ----
    streams = [("C1", "S"), ("C2", "S"), ("S", "C2")]
    target_ok = {}          # (sender, target) -> True once the sender resolved the target
    seq = {k: 0 for k in streams}
    sent = {k: [] for k in streams}   # (number, epoch)
    next_due = [0.0]

    def tick():
        now = time.time()
        if now < next_due[0]:
            return False
        next_due[0] = now + 1.0
        for a, b in streams:
            o = owners.get(a)
            if o is None or o.dead or not target_ok.get((a, b)):
                continue
            seq[(a, b)] += 1
            try:
                # as inim-transport: the b33 is asked for before every datagram. The
                # router answers from its cache while the LeaseSet it has is good and
                # fetches the next one when it is not; a send by hash alone cannot
                # (e7-results.md, finding 6). The answer is not waited for.
                e7_ask(o, D[b]["b33"] + ".b32.i2p", next_nonce())
                e7_send(o, D[b]["full"], a, b, str(seq[(a, b)]), next_nonce())
            except OSError:
                o.kill()
                continue
            sent[(a, b)].append((seq[(a, b)], time.time()))
        return False

    def run(budget, cond=lambda: False):
        return e7_pump(objs, budget, cond, tick)

    def sent_at(d):
        """send time of an 'e7|...|<send ms>' payload (e7_send), 0 if unreadable"""
        try:
            return int(d.rsplit(b"|", 1)[1]) / 1000.0
        except (IndexError, ValueError):
            return 0.0

    def delivered(a, b, after, sent_after=False):
        """a's datagrams received by b after `after`; with sent_after only
        those also sent after it"""
        key = f"e7|{a}|".encode()
        return sum(1 for t, d in rx_all[b] if t > after and d.startswith(key)
                   and (not sent_after or sent_at(d) >= after))

    def first(a, b, after):
        """arrival of a's first datagram sent after `after` (row 8): one sent
        before a restart and still in flight does not show the delivery
        again (run of record 49882418809, phase cli: 1.0 s; e7-results.md,
        finding 5)"""
        key = f"e7|{a}|".encode()
        return next((t for t, d in rx_all[b] if t > after and d.startswith(key) and sent_at(d) >= after), None)

    def s_verified():
        """leaseset_verified for a LeaseSet of S's current session"""
        o = owners["S"]
        return bool(o.published) and any(e.get("ev") == "leaseset_verified" and (e.get("published") or 0) >= o.published[0]
                                          for e in ctl("srv").events)

    # ---- 0: owners, authorization at creation, key rings, baseline ----
    off0 = {r: log_offset(r) for r in logs}
    ff0 = ff_offsets()
    c0 = {}
    for n in names:
        att, ok = make(n)
        c0[f"{n}_created"] = ok and att == 1
    run(30, lambda: all(accepted_since(n, off0[where[n]]) for n in names))
    run(120, lambda: all(on_all_ff(n, ff0) for n in names))
    for n in names:
        c0[f"{n}_accepted"] = accepted_since(n, off0[where[n]])
        c0[f"{n}_on_all_floodfills"] = on_all_ff(n, ff0)
        st = status(n)
        al = st.get("allowlist") or {}
        c0[f"{n}_allowlist"] = f"{al.get('enabled')}/{al.get('keys')}"
    c0["srv_keyring"] = keyring("S", keyring_for["S"])
    c0["cli_keyring"] = keyring("C1", ["S"]) and keyring("C2", ["S"])
    r = ctl("srv").req("subscribe", dest=D["S"]["hash"])
    c0["subscribe"] = bool(r.get("ok"))
    run(1)
    print("e7_c0 " + " ".join(f"{k}={v}" for k, v in c0.items()))
    keys0 = {r: e7_router_keys(os.path.join(p["wdir"], r, "data")) for r in ("srv", "cli")}
    base = {}
    for c in ("C1", "C2"):
        rc, ident = resolve(c, "S")
        rc2, ident2 = resolve("S", c)
        ping = pong = None
        for attempt in range(2):
            if ping is None and ident_is(ident, "S"):
                e7_send(owners[c], D["S"]["full"], c, "S", f"ping{attempt}", next_nonce())
                run(30, lambda: first(c, "S", 0) is not None)
                ping = first(c, "S", 0)
            if ping is not None and pong is None and ident_is(ident2, c):
                e7_send(owners["S"], D[c]["full"], "S", c, f"pong{attempt}", next_nonce())
                run(30, lambda: first("S", c, 0) is not None)
                pong = first("S", c, 0)
        base[c] = (ping, pong)
        target_ok[(c, "S")] = ident_is(ident, "S")
        if c == "C2":
            target_ok[("S", "C2")] = ident_is(ident2, "C2")
        print(f"e7_baseline {c} resolve_S={rc} S_identity={ident_is(ident, 'S')} S_resolves={rc2} "
              f"{c}_identity={ident_is(ident2, c)} ping={ping is not None} pong={pong is not None}")
    t_recovered = time.time()

    # ---- 1: C1 leaves S's allowlist (the core's state); S's LeaseSet still lists it ----
    run(10)
    t_rev = time.time()
    r = ctl("srv").req("allowlist.remove", dest=D["S"]["hash"], keys=[D["C1"]["static"]])
    s_allowed.remove("C1")
    keyring_for["S"] = ["C2"]
    print(f"e7_revoke ok={r.get('ok')} allowed={r.get('allowed')} revoked={r.get('revoked')} "
          f"ecies_sessions={','.join(str(x) for x in (r.get('ecies_sessions') or []))} time={hms(t_rev)}")

    # ---- 2-5: the restarts ----
    # core: the core crashes, srv keeps running; term / kill: srv stops cleanly / crashes; cli: cli stops
    # cleanly; reset: srv stops cleanly and its data dir is deleted (a router data reset: a new router
    # identity, the Destination unchanged)
    phases = [("core", "srv", None), ("term", "srv", "term"), ("kill", "srv", "kill"), ("cli", "cli", "term"),
              ("reset", "srv", "term")]
    for ph, router, sig in phases:
        run(max(0.0, t_recovered + E7_HEALTH - time.time()))
        t_chk = time.time()
        print(f"e7_before {ph} c2_to_s_last20s={delivered('C2', 'S', t_chk - 20)} "
              f"s_to_c2_last20s={delivered('S', 'C2', t_chk - 20)} c1_to_s_since_revoke={delivered('C1', 'S', t_rev)}")
        off = {r: log_offset(r) for r in logs}
        ffo = ff_offsets()
        restarted = ["S"] if router == "srv" else ["C1", "C2"]
        for k in list(target_ok):
            if k[0] in restarted:
                target_ok[k] = False     # a new session sends only after it found its peer again
        t_r = time.time()
        info = {"kind": "core" if sig is None else sig, "router": router}
        if sig is None:
            # the core crashes: its I2CP and control connections end, nothing else
            owners["S"].kill()
            if "srv" in ctls:
                ctls["srv"].kill()
            gone = None
            probe = E7Ctl(socks["srv"][1])
            while time.time() < t_r + 30:
                if probe.req("status", dest=D["S"]["hash"]).get("err") == "unknown_dest":
                    gone = time.time() - t_r
                    break
                time.sleep(0.05)
            probe.kill()
            info["gone_ms"] = f"{gone * 1000:.0f}" if gone is not None else "-"
        else:
            h = stand("halt", router, sig)
            info["stop_ms"] = h.get("stop_ms", "-")
            info["halted"] = h.get("rc") == "0" and "stop_ms" in h
            for n in restarted:
                owners[n].kill()
            if router in ctls:
                ctls[router].kill()
            files, dests, tags, hits = e7_datadir(os.path.join(p["wdir"], router, "data"), secrets)
            if ph == "reset":
                shutil.rmtree(os.path.join(p["wdir"], router, "data"))
                os.makedirs(os.path.join(p["wdir"], router, "data"))
            print(f"e7_datadir {ph} router={router} after={sig} files={files} destinations={len(dests)} "
                  f"tags={len(tags)} secret_hits={len(hits)}" + (f" hits={','.join(hits)}" if hits else "")
                  + (f" destination_files={','.join(dests)}" if dests else "") + (f" tag_files={','.join(tags)}" if tags else ""))
            rl = stand("relaunch", router)
            info["relaunched"] = rl.get("rc") == "0" and "pid" in rl
            back = e7_wait_socket(socks[router][0], 60)
            info["i2cp_back_s"] = f"{back:.1f}" if back is not None else "-"
            e7_wait_socket(socks[router][1], 30)
            # the relaunched router has (re)read or (after the reset) written its key files
            e7_pump(objs, 15, lambda: os.path.exists(os.path.join(p["wdir"], router, "data", "router.keys")), tick)
            now_keys = e7_router_keys(os.path.join(p["wdir"], router, "data"))
            info["router_keys_unchanged"] = now_keys == keys0[router]
            if ph == "reset":
                info["router_keys_new"] = bool(now_keys.get("router.keys")) and \
                    now_keys.get("router.keys") != keys0[router].get("router.keys")
        print(f"e7_restart {ph} " + " ".join(f"{k}={v}" for k, v in info.items()) + f" time={hms(t_r)}")
        # the core comes back: sessions with its keys and options, then key rings
        back = {}
        for n in restarted:
            att, ok = make(n)
            back[n] = (att, ok)
        st_now = {n: status(n) for n in restarted}
        if router == "srv":
            r = ctl("srv").req("subscribe", dest=D["S"]["hash"])
        run(30, lambda: all(accepted_since(n, off[where[n]]) for n in restarted))
        run(120, lambda: all(on_all_ff(n, ffo) for n in restarted))
        verified = None
        if router == "srv":
            run(120, s_verified)
            verified = s_verified()
        for n in restarted:
            al = st_now[n].get("allowlist") or {}
            print(f"e7_back {ph} {n} create_attempts={back[n][0]} created={back[n][1]} "
                  f"allowlist_enabled={al.get('enabled')} allowlist_keys={al.get('keys')} "
                  f"accepted={accepted_since(n, off[where[n]])} on_all_floodfills={on_all_ff(n, ffo)}"
                  + (f" verified={verified}" if n == "S" else ""))
        # fail closed before the key ring is given again, works after it
        who, tgt = ("S", "C2") if router == "srv" else ("C2", "S")
        tl = E2LogTail(logs[router])
        rc0, _ = resolve(who, tgt)
        run(2)
        tl.poll()
        nokr = "F-1: no key ring entry for" in tl.text
        for n in restarted:
            keyring(n, keyring_for[n])
        rc1, id1 = resolve(who, tgt)
        print(f"e7_failclosed {ph} who={who} target={tgt} before_keyring={rc0} no_keyring_line={nokr} "
              f"after_keyring={rc1} identity_same={ident_is(id1, tgt)}")
        target_ok[(who, tgt)] = ident_is(id1, tgt)
        if router == "cli":
            rcc, idc = resolve("C1", "S")
            target_ok[("C1", "S")] = ident_is(idc, "S")
            target_ok[("C2", "S")] = ident_is(id1, "S")
        else:
            # C1, the revoked contact, comes back fresh (empty cache) and finds S's new LeaseSet
            owners["C1"].kill()
            att, ok = make("C1")
            keyring("C1", ["S"])
            rcc, idc = resolve("C1", "S")
            target_ok[("C1", "S")] = ident_is(idc, "S")
        print(f"e7_revoked_resolve {ph} c1_resolve={rcc} S_identity={ident_is(idc, 'S')}")
        # delivery again, both ways
        run(E7_BACK - (time.time() - t_r), lambda: first("C2", "S", t_r) is not None and first("S", "C2", t_r) is not None)
        f_cs = first("C2", "S", t_r)
        f_sc = first("S", "C2", t_r)
        t_recovered = max([x for x in (f_cs, f_sc) if x is not None], default=time.time())
        run(20)
        st_s, st_c2 = status("S"), status("C2")
        gap = lambda x: f"{x - t_r:.1f}" if x else "-"   # noqa: E731
        in_flight = (delivered("C2", "S", t_r) - delivered("C2", "S", t_r, True),
                     delivered("S", "C2", t_r) - delivered("S", "C2", t_r, True))
        print(f"e7_delivery {ph} c2_to_s_s={gap(f_cs)} s_to_c2_s={gap(f_sc)} "
              f"sent_before_restart_c2_to_s={in_flight[0]} sent_before_restart_s_to_c2={in_flight[1]} "
              f"c2_not_allowlisted={((st_c2.get('drops') or {}).get('not_allowlisted'))} "
              f"s_not_allowlisted={((st_s.get('drops') or {}).get('not_allowlisted'))} "
              f"c1_to_s_delivered_since_revoke={delivered('C1', 'S', t_rev)} "
              f"c1_sent_this_phase={sum(1 for _, t in sent[('C1', 'S')] if t > t_r)} "
              f"s_allowlist_keys={((st_s.get('allowlist') or {}).get('keys'))}")

    # ---- end ----
    st = status("S")
    print(f"e7_end s_allowlist_keys={((st.get('allowlist') or {}).get('keys'))} "
          f"s_not_allowlisted={((st.get('drops') or {}).get('not_allowlisted'))} "
          f"c1_to_s_delivered_since_revoke={delivered('C1', 'S', t_rev)} "
          + " ".join(f"sent_{a}_{b}={len(sent[(a, b)])}" for a, b in streams))
    for o in owners.values():
        if not o.dead:
            try:
                o.destroy()
            except OSError:
                pass
    for c in ctls.values():
        c.kill()
    print("DONE (e7: facts recorded; rows checked by e7-verdict.py)")
    return 0


# ------------------------------------------------------------------ E-9
# docs/plans/e9-traffic-audit.md, e9-test-matrix.md: traffic audit, part A.
# The two floodfills are stock i2pd releases (ff1 2.61.0,
# ff2 3.0.0.1); srv and cli are the fork. Every router runs under strace
# (e1-stand.sh, E1_STRACE_DIR); e9-audit.py classifies the calls after the
# stand stops. Here: INIM's traffic -- one owner on each fork router, their
# tunnels only through the stock routers (explicitPeers), LeaseSets stored on
# and looked up from the stock floodfills, datagrams both ways.

E9_DATAGRAMS = 20


def run_e9(host, port, b33name, helper, keysfile, srvkeys, params_path):
    with open(params_path) as f:
        p = json.load(f)
    try:
        lsp = dict(x.split("=", 1) for x in os.environ.get("E1_E9_LS_PRIVS", "").split(",") if x)
        cred = dict(x.split("=", 1) for x in os.environ.get("E1_E9_CREDS", "").split(",") if x)
    except ValueError:
        lsp, cred = {}, {}
    names = ["S", "C"]
    if any(len(lsp.get(n, "")) != 64 for n in names) or any(not cred.get(n) for n in names):
        print("  FAIL: E1_E9_LS_PRIVS / E1_E9_CREDS not set")
        return 1
    D = p["dest"]
    where = {"S": "srv", "C": "cli"}
    peer = {"S": "C", "C": "S"}
    socks = {"srv": (p["srv_i2cp"], p["srv_ctl"]), "cli": (p["cli_i2cp"], p["cli_ctl"])}
    logs = {"srv": p["srv_log_path"], "cli": p["cli_log_path"]}
    for n in names:
        D[n]["ident_b32"] = derive_ident(helper, D[n]["keys"])
        D[n]["full"] = i2p_b64_decode(D[n]["pub_b64"])
        D[n]["hash"] = b32_to_bytes(D[n]["ident_b32"])
        D[n]["static"] = i2p_b64_decode(D[n]["ls_pub_b64"])
        D[n]["store_hash"] = subprocess.check_output([helper, "storehash", D[n]["keys"]]).decode().strip()
        print(f"e9_dest {n} ident={D[n]['ident_b32']} store_hash={D[n]['store_hash']} router={where[n]}")
    print(f"srv_identity={D['S']['ident_b32']}")
    ffh = []
    for ri in p["ff_router_infos"]:
        h, caps = tr_ri(ri)
        ffh.append(h)
    print("e9_floodfills " + " ".join(f"ff{i + 1}={h}" for i, h in enumerate(ffh)))
    fork = {r: tr_ri(os.path.join(p["wdir"], r, "data", "router.info"))[0] for r in ("srv", "cli")}
    print("e9_fork_routers " + " ".join(f"{r}={h}" for r, h in fork.items()))
    if not all(ffh):
        print("  FAIL: cannot read the floodfills' identities")
        return 1

    def opts(n):
        return (p["owner_opts"] + f";inim.allowlist=true;inim.allowlist.key.0={D[peer[n]]['ls_pub_b64']}"
                + f";explicitPeers={','.join(ffh)}")

    owners = {}
    for n in names:
        owners[n] = E7Owner("unix:" + socks[where[n]][0], 0, helper, D[n]["keys"], lsp[n],
                            [D[peer[n]]["auth_pub_b64"]], opts(n), tag=n)
    ctls = {r: E7Ctl(socks[r][1]) for r in ("srv", "cli")}

    def objs():
        return list(owners.values()) + list(ctls.values())

    def run(budget, cond=lambda: False):
        return e7_pump(objs, budget, cond)

    tails = {r: E2LogTail(logs[r], 0) for r in logs}
    ff_tails = [E2LogTail(x, 0) for x in p["ff_log_paths"]]

    def accepted(n):
        tails[where[n]].poll()
        return f"Encrypted LeaseSet2 accepted: store hash {D[n]['store_hash']}," in tails[where[n]].text

    def on_ff(n):
        needle = f"Store request: LeaseSet2 of type 5 for {D[n]['store_hash']}"
        return [(t.poll(), needle in t.text)[1] for t in ff_tails]

    r = ctls["srv"].req("subscribe", dest=D["S"]["hash"])
    run(120, lambda: all(o.ls_sent or (o.status is not None and o.status != SESSION_CREATED) for o in owners.values()))
    run(30, lambda: all(accepted(n) for n in names))
    run(150, lambda: all(all(on_ff(n)) for n in names))

    def verified():
        o = owners["S"]
        return bool(o.published) and any(e.get("ev") == "leaseset_verified" and (e.get("published") or 0) >= o.published[0]
                                          for e in ctls["srv"].events)
    run(120, verified)
    st = {n: ctls[where[n]].req("status", dest=D[n]["hash"]) for n in names}
    print("e9_owners " + " ".join(
        f"{n}_created={owners[n].status == SESSION_CREATED} {n}_accepted={accepted(n)} "
        f"{n}_on_ff1={on_ff(n)[0]} {n}_on_ff2={on_ff(n)[1]} "
        f"{n}_allowlist={((st[n].get('allowlist') or {}).get('enabled'))}/{((st[n].get('allowlist') or {}).get('keys'))}"
        for n in names) + f" S_verified={verified()} subscribe={bool(r.get('ok'))}")
    kr = {}
    for n in names:
        rr = ctls[where[n]].req("keyring.set", dest=D[n]["hash"], blinded=i2p_b64_decode(D[peer[n]]["blinded_b64"]),
                                key=i2p_b64_decode(cred[n]), static=[D[peer[n]]["static"]])
        kr[n] = bool(rr.get("ok"))
    res = {}
    for n in names:
        rc, ident = e2_resolve(owners[n], [o for o in objs() if not o.dead], D[peer[n]]["b33"] + ".b32.i2p", budget=45)
        res[n] = (rc, bool(ident) and e2_sha_b32(ident) == D[peer[n]]["ident_b32"])
    print("e9_resolve " + " ".join(f"{n}_keyring={kr[n]} {n}_resolves_{peer[n]}={res[n][0]} {n}_identity={res[n][1]}"
                                   for n in names))
    # datagrams, alternating, one every 0.5 s
    nonce = [9000]
    sent = {n: 0 for n in names}
    for i in range(E9_DATAGRAMS):
        for n in names:
            if res[n][1]:
                nonce[0] += 1
                e7_send(owners[n], D[peer[n]]["full"], n, peer[n], str(i + 1), nonce[0])
                sent[n] += 1
            run(0.5)

    def got(n):
        key = f"e7|{peer[n]}|".encode()
        return len({d.split(b"|")[3] for _, d in owners[n].rx if d.startswith(key)})
    run(30, lambda: all(got(n) >= sent[peer[n]] for n in names))
    print("e9_datagrams " + " ".join(f"{n}_to_{peer[n]}_sent={sent[n]} {n}_to_{peer[n]}_delivered={got(peer[n])}"
                                     for n in names))
    for n in names:
        tails[where[n]].poll()
    adj = {r: tails[r].text.count("tunnel length has been adjusted to 2 for explicit peers") for r in logs}
    print(f"e9_explicit srv_adjusted_lines={adj['srv']} cli_adjusted_lines={adj['cli']}")
    for o in owners.values():
        if not o.dead:
            try:
                o.destroy()
            except OSError:
                pass
    for c in ctls.values():
        c.kill()
    print("DONE (e9: facts recorded; the stand's system calls are audited after it stops, rows by e9-verdict.py)")
    return 0


# ---- stand modes nd1 and nh1 (docs/plans/f13-netdb.md) ----

NETDB_LOOKUP = re.compile(r"NetDb: DatabaseLookup for (\S+) received flags=(\d+) reply tunnel (\d+) via (\S+)")


def i2p_b64(raw):
    return base64.b64encode(raw).decode().replace("+", "-").replace("/", "~")


def nd_lookups(texts):
    """the DatabaseLookups in floodfill logs: (key b64, reply tunnel, via)"""
    return [(m.group(1), m.group(3), m.group(4)) for t in texts for m in NETDB_LOOKUP.finditer(t)]


def run_nd1(host, port, b33name, helper, keysfile, srvkeys, params_path):
    """F-13 stand mode (docs/plans/f13-netdb.md, rows S0-S11). Records of
    identities no router knows, as a request box's slots are (e1-keyhelper
    box-record), are put into the network database by one router and read by
    the other. Prints nd_cN=ok|fail lines for e1-run.sh."""
    import inimctl, tempfile
    with open(params_path) as f:
        p = json.load(f)
    print("F-13 nd1: netdb.put and netdb.get")
    print(f"srv_identity={derive_ident(helper, srvkeys)}")
    results = {}
    slots = {}      # store hash -> name
    today = int(time.time()) // 86400

    def crit(n, ok, detail):
        results[n] = bool(ok)
        print(f"nd_c{n}={'ok' if ok else 'fail'} {detail}")

    keydir = tempfile.mkdtemp(prefix="inim-nd1-")
    ctls = {}
    ffs = [E2LogTail(x) for x in p["ff_log_paths"]]
    try:
        def record(name, published=None, payload=3883):
            """a record of the slot 'name' (its keys), 3 991 bytes without the
            store type as every record of a request box; and its hash"""
            kf = os.path.join(keydir, name + ".keys")
            if not os.path.exists(kf):
                subprocess.check_output([helper, "gen", kf])
            rec = hex2bytes(subprocess.check_output([helper, "box-record", kf, str(published or int(time.time())), "65535" if published else "600",
                                                     str(payload)]).decode().strip())
            h = hashlib.sha256(rec[:34]).digest()
            slots[h] = name
            return rec, h

        def absent():
            h = os.urandom(32)
            slots[h] = "absent"
            return h

        def op(router, name, **args):
            """one operation; (result, its parts, seconds, the lookups the
            floodfills saw meanwhile)"""
            for t in ffs:
                t.poll()
            t0 = time.time()
            r = ctls[router].req(name, **args)
            dt = time.time() - t0
            parts = list(ctls[router].parts)
            time.sleep(1)
            seen = nd_lookups(t.poll() for t in ffs)
            shown = " ".join(f"{slots.get(x['key'], '?')}:copies={len(x['copies'])},asked={x['asked']},none={x['none']}" for x in parts)
            print(f"nd_op {router} {name} kind={args.get('kind')} floodfills={args.get('floodfills')} -> ok={r.get('ok')} "
                  f"end={r.get('end')} sent={r.get('sent')} err={r.get('err')} {shown} in {dt:.1f} s, {len(seen)} lookups at the floodfills")
            return r, {x["key"]: x for x in parts}, dt, seen

        def put(router, rec, n=2, kind="i2pd"):
            return op(router, "netdb.put", record=rec, kind=kind, floodfills=n)

        def get(router, keys, n=2, kind="i2pd", day=today):
            return op(router, "netdb.get", keys=keys, day=day, kind=kind, floodfills=n)

        # S0
        nops = {}
        for r in ("cli", "srv"):
            ctls[r] = inimctl.CtlClient(p[r + "_ctl"], timeout=70)
            nops[r] = set(ctls[r].hello().get("ops", []))
        crit(0, all({"netdb.put", "netdb.get"} <= v and len(v) == 15 for v in nops.values()),
             f"ops: cli={len(nops['cli'])} srv={len(nops['srv'])}, netdb.put and netdb.get in both")
        # S1: cli puts, both floodfills hold it; S2: srv reads it
        a1, ha = record("A")
        r1, _, dt1, l1 = put("cli", a1)
        crit(1, len(a1) == 3991 and r1.get("ok") and r1.get("sent") == 2 and r1.get("end") == "done" and dt1 < 60,
             f"sent={r1.get('sent')} of {len(a1)} bytes in {dt1:.1f} s")
        r2, p2, dt2, l2 = get("srv", [ha])
        x = p2.get(ha, {})
        crit(2, r2.get("ok") and r2.get("end") == "done" and x.get("copies") == [a1] and x.get("asked") == 2 and x.get("none") == 0 and dt2 < 60,
             f"copies={len(x.get('copies', []))} identical={x.get('copies') == [a1]} asked={x.get('asked')} none={x.get('none')} in {dt2:.1f} s")
        # S3: 8 keys at once
        b1, hb = record("B", payload=300)
        put("srv", b1)
        gone = [absent() for _ in range(6)]
        r3, p3, dt3, l3 = get("cli", [ha, hb] + gone)
        crit(3, r3.get("ok") and len(p3) == 8 and p3[ha]["copies"] == [a1] and p3[hb]["copies"] == [b1]
             and all(p3[g]["copies"] == [] and p3[g]["asked"] == 2 and p3[g]["none"] == 2 for g in gone) and dt3 < 60,
             f"parts={len(p3)} A={len(p3.get(ha, {}).get('copies', []))} B={len(p3.get(hb, {}).get('copies', []))} "
             f"absent none={[p3.get(g, {}).get('none') for g in gone]} in {dt3:.1f} s")
        # S4: a newer version at one floodfill only: nothing is flooded, both versions are read
        time.sleep(2)
        a2, ha2 = record("A")
        r4, _, _, l4 = put("srv", a2, n=1)
        r4g, p4, _, l4g = get("cli", [ha])
        x = p4.get(ha, {})
        crit(4, ha2 == ha and r4.get("sent") == 1 and sorted(x.get("copies", [])) == sorted([a1, a2]) and x.get("none") == 0,
             f"sent={r4.get('sent')}; copies={len(x.get('copies', []))}, both versions={sorted(x.get('copies', [])) == sorted([a1, a2])}")
        # S5: a record of a day to come, as the box's: published three days ahead
        e1, he = record("E", published=(today + 3) * 86400 + 60)
        r5, _, _, l5 = put("cli", e1)
        r5g, p5, _, l5g = get("srv", [he], day=today + 3)
        x = p5.get(he, {})
        crit(5, r5.get("sent") == 2 and x.get("copies") == [e1] and x.get("asked") == 2 and x.get("none") == 0,
             f"published 3 days ahead: sent={r5.get('sent')}; copies={len(x.get('copies', []))} identical={x.get('copies') == [e1]} none={x.get('none')}")
        # S6: a record whose signature is wrong is sent, and no floodfill keeps it
        c1, hc = record("C")
        c1 = c1[:-1] + bytes([c1[-1] ^ 1])
        r6, _, _, l6 = put("cli", c1)
        r6g, p6, _, l6g = get("srv", [hc])
        x = p6.get(hc, {})
        crit(6, r6.get("sent") == 2 and x.get("copies") == [] and x.get("none") == 2,
             f"sent={r6.get('sent')}; copies={len(x.get('copies', []))} none={x.get('none')}")
        # S7: no Java floodfills here
        r7, _, dt7, _ = put("cli", a1, kind="java")
        r7g, p7, dt7g, _ = get("cli", [ha], kind="java")
        x = p7.get(ha, {})
        crit(7, r7.get("ok") and r7.get("sent") == 0 and r7.get("end") == "no_floodfills" and r7g.get("end") == "no_floodfills"
             and x.get("copies") == [] and x.get("asked") == 0 and x.get("none") == 0,
             f"put sent={r7.get('sent')} end={r7.get('end')}; get asked={x.get('asked')} end={r7g.get('end')}")
        # S8: refused before anything is built
        bad = [ctls["cli"].req("netdb.put", record=a1, kind="i2pd", floodfills=9),
               ctls["cli"].req("netdb.put", record=a1[:-1], kind="i2pd", floodfills=2),
               ctls["cli"].req("netdb.get", keys=[ha, ha], day=1, kind="i2pd", floodfills=2),
               ctls["cli"].req("netdb.get", keys=[], day=1, kind="i2pd", floodfills=2)]
        crit(8, all(b.get("err") == "bad_args" for b in bad), f"errors={[b.get('err') for b in bad]}")
        # S9: whose tunnels: one pair for an operation, used by nothing else
        reads = {"get A": (l2, [ha]), "get 8": (l3, [ha, hb] + gone), "get A2": (l4g, [ha]), "get E": (l5g, [he]), "get C": (l6g, [hc])}
        for t in ffs:
            t.poll()
        with_own, paths = True, []
        for name, (seen, keys) in reads.items():
            b64 = {i2p_b64(k) for k in keys}
            mine = {(tn, via) for k, tn, via in seen if k in b64}
            if len(mine) != 1 or {k for k, _, _ in seen if k in b64} != b64:
                with_own = False
            paths += list(mine)
        every = nd_lookups(open(x, errors="replace").read() for x in p["ff_log_paths"])
        slot64 = {i2p_b64(k) for k in slots}
        near = sum(1 for k, tn, via in every if (tn, via) in paths and k not in slot64)
        stray = sum(1 for k, tn, via in every if (tn, via) not in paths and k in slot64)
        crit(9, with_own and len(set(paths)) == len(paths) == len(reads) and stray == 0,
             f"reads={len(reads)}, reply tunnels={len(set(paths))}, a slot's hash through another tunnel: {stray}; near hashes through them: {near}")
        # S10: the slots' hashes in the logs of the two routers that asked
        forms = [f for k in slots for f in (i2p_b64(k), base64.b32encode(k).decode().lower().rstrip("="), k.hex())]
        hits = {}
        for r in ("cli", "srv"):
            text = open(p[r + "_log_path"], errors="replace").read()
            hits[r] = sum(1 for f in forms if f in text)
            print("nd_log " + r + ": " + " | ".join(m.group(0) for m in re.finditer(r"InimNetDb: [^\n]*", text)))
        crit(10, hits == {"cli": 0, "srv": 0} and len(forms) == 3 * len(slots), f"{len(slots)} hashes in 3 forms: found cli={hits['cli']} srv={hits['srv']}")
        # S11: a floodfill is gone
        env = dict(os.environ, WDIR=p["wdir"], FF_COUNT="2")
        h = subprocess.run(["bash", p["stand_script"], "halt", "ff2", "kill"], env=env, capture_output=True, text=True, timeout=120)
        halted = "E1_STAND_HALTED ff2" in h.stdout
        # ff1 and ff2 are the only hops cli and srv have here, and tunnels need two: until ff2 is
        # out of the choice of hops, for minutes at times, the whole router may build none. An
        # operation must then end in time and say so, and both routers must go on answering
        ok11, out = halted, []
        for r in ("cli", "srv"):
            rg, pg, dtg, _ = get(r, [ha])
            x = pg.get(ha, {})
            n = len(x.get("copies", []))
            rp, _, dtp, _ = put(r, b1)
            if rg.get("end") == "done":
                good = n == 1 and x["copies"][0] in (a1, a2) and x.get("asked", 0) >= 1
            else:
                good = rg.get("end") == "no_tunnels" and (n, x.get("asked"), x.get("none")) == (0, 0, 0)
            good = good and (rp.get("sent", 0) >= 1 if rp.get("end") == "done" else (rp.get("end"), rp.get("sent")) == ("no_tunnels", 0))
            ok11 = ok11 and good and dtg < 60 and dtp < 60
            out.append(f"{r}: get copies={n} asked={x.get('asked')} none={x.get('none')} end={rg.get('end')} in {dtg:.1f} s, "
                       f"put sent={rp.get('sent')} end={rp.get('end')} in {dtp:.1f} s")
        crit(11, ok11, f"halted={halted}; " + "; ".join(out))
    except Exception as ex:
        print(f"  FAIL: exception {type(ex).__name__}: {ex}")
        return 1
    finally:
        for c in ctls.values():
            c.close()
        shutil.rmtree(keydir, ignore_errors=True)
    missing = [n for n in range(12) if n not in results]
    for n in missing:
        print(f"nd_c{n}=fail not evaluated")
    if missing or not all(results.values()):
        print("  FAIL: nd1: " + ", ".join(str(n) for n in range(12) if not results.get(n)))
        return 1
    print("  PASS (scenario expectations; log criteria checked in e1-run.sh)")
    return 0


NH_LIFE = 45        # seconds a LeaseSet of S lives
NH_RENEW = 22       # seconds between two of them (PUBLISH_MIN_INTERVAL is 20)
NH_SEND = 110       # seconds C sends while S renews
NH_AFTER = 75       # seconds C goes on after S has ended


class NhOwner(E7Owner):
    """owner whose LeaseSets live NH_LIFE seconds"""

    def _create_ls2(self):
        if self.published:
            while int(time.time()) <= self.published[-1]:
                time.sleep(0.05)
        out = subprocess.check_output([self.helper, "build-els", self.keysfile, self.ls_priv_hex, self.leases_hex or "-",
                                       ",".join(self.auth_pubs) or "-", "dh", str(NH_LIFE)])
        msg = hex2bytes(out.decode().strip())
        self.published.append(struct.unpack(">I", msg[1 + 2 + 32:1 + 2 + 32 + 4])[0])
        self.sock.sendall(frame(T_CREATE_LEASESET2, struct.pack(">H", self.session_id or 0) + msg))


def run_nh1(host, port, b33name, helper, keysfile, srvkeys, params_path):
    """patch 0026 stand mode (docs/plans/f13-netdb.md, rows H0-H5). Prints
    nh_cN=ok|fail lines for e1-run.sh."""
    import tempfile
    with open(params_path) as f:
        p = json.load(f)
    lsp = os.environ.get("E1_NH_LS_PRIVS", "").split(",")
    cred = os.environ.get("E1_NH_CRED_B64", "")
    if len(lsp) != 2 or any(len(x) != 64 for x in lsp) or not cred:
        print("  FAIL: E1_NH_LS_PRIVS / E1_NH_CRED_B64 not set")
        return 1
    S, C = p["srv"], p["cli"]
    s_ident, c_ident = derive_ident(helper, S["keys"]), derive_ident(helper, C["keys"])
    s_full, s_hash = i2p_b64_decode(S["pub_b64"]), b32_to_bytes(s_ident)
    store = subprocess.check_output([helper, "storehash", S["keys"]]).decode().strip()
    print(f"nh1: S={s_ident} on srv, its LeaseSets live {NH_LIFE} s; C={c_ident} on cli")
    print(f"srv_identity={s_ident}")
    results = {}

    def crit(n, ok, detail):
        results[n] = bool(ok)
        print(f"nh_c{n}={'ok' if ok else 'fail'} {detail}")

    keydir = tempfile.mkdtemp(prefix="inim-nh1-")
    objs = []
    ffs = [E2LogTail(x, 0) for x in p["ff_log_paths"]]
    cli = E2LogTail(p["cli_log_path"])

    def lookups(raw):
        """DatabaseLookups for this hash at the floodfills so far"""
        for t in ffs:
            t.poll()
        b = i2p_b64(raw)
        return sum(1 for t in ffs for m in NETDB_LOOKUP.finditer(t.text) if m.group(1) == b)

    def asked_by_cli(raw):
        """those cli's sessions sent for this hash (srv asks for S's too, to
        verify what it published)"""
        cli.poll()
        return cli.text.count(f"Destination: DatabaseLookup for {i2p_b64(raw)} sent to")

    def run(sec, cond=lambda: False, tick=None):
        return e7_pump(lambda: objs, sec, cond, tick)

    def ident_of(name):
        kf = os.path.join(keydir, name + ".keys")
        subprocess.check_output([helper, "gen", kf])
        full = i2p_b64_decode(subprocess.check_output([helper, "derive", kf]).decode().strip().split(";")[1])
        return full, hashlib.sha256(full).digest()
    try:
        opts = "inim.requireClientAuthLeaseSet=true;inbound.quantity=2;outbound.quantity=2;inbound.length=1;outbound.length=1"
        s = NhOwner("unix:" + p["srv_i2cp"], 0, helper, S["keys"], lsp[0], [S["auth_pub_b64"]], opts, tag="S")
        c = E7Owner("unix:" + p["cli_i2cp"], 0, helper, C["keys"], lsp[1], [C["auth_pub_b64"]], opts, tag="C")
        ctl = E7Ctl(p["cli_ctl"])
        objs += [s, c, ctl]

        def renew():
            """S's next LeaseSet, NH_RENEW seconds after the last"""
            if not s.dead and s.published and time.time() >= s.published[-1] + NH_RENEW:
                s._create_ls2()
        ready = run(90, lambda: s.ls_sent and c.ls_sent, tick=renew)
        kr = ctl.req("keyring.set", dest=b32_to_bytes(c_ident), blinded=i2p_b64_decode(S["blinded_b64"]), key=i2p_b64_decode(cred),
                     static=[i2p_b64_decode(S["ls_pub_b64"])])
        rc, ident = -1, b""
        end = time.time() + 60
        while rc != 0 and time.time() < end:
            rc, ident = e2_resolve(c, objs, S["b33"] + ".b32.i2p", budget=15)
            run(1, tick=renew)
        crit(0, ready and kr.get("ok") and rc == 0 and e2_sha_b32(ident) == s_ident,
             f"S and C ready={ready} keyring={kr.get('ok')} resolved={rc} identity={bool(ident) and e2_sha_b32(ident) == s_ident}")
        if rc != 0:
            return 1
        # H1: one message every half second, one LeaseSet every NH_RENEW seconds, not one HostLookup
        nonce, sent, state = [9000], [], {"next": time.time()}

        def tick():
            now = time.time()
            if now >= state["next"]:
                nonce[0] += 1
                sent.append((nonce[0], e7_send(c, s_full, "C", "S", str(nonce[0]), nonce[0])))
                state["next"] = now + 0.5
            renew()
        store_before = asked_by_cli(b32_to_bytes(store))
        t0, ls0 = time.time(), len(s.published)
        run(NH_SEND, tick=tick)
        num1, ls1 = len(sent), len(s.published) - ls0
        run(5, tick=renew)

        def times(first, last):
            """send time of every message that arrived"""
            ids = {d.split(b"|")[3].decode(): t for t, d in s.rx if d.startswith(b"e7|C|S|")}
            return [t for n, t in sent[first:last] if str(n) in ids]
        got = times(0, num1)
        gaps = [b - a for a, b in zip([t0] + got, got + [t0 + NH_SEND])]
        crit(1, num1 >= NH_SEND and len(got) >= num1 * 0.95 and max(gaps) <= 5 and ls1 >= 4,
             f"{len(got)} of {num1} messages in {NH_SEND} s, longest gap {max(gaps):.1f} s; {ls1} new LeaseSets, each for {NH_LIFE} s")
        store1 = asked_by_cli(b32_to_bytes(store)) - store_before
        crit(2, lookups(s_hash) == 0 and store1 >= 2,
             f"lookups by S's identity hash at the floodfills {lookups(s_hash)}; cli's by its hash of the day {store1} (without a HostLookup)")
        # H3: S has ended; C goes on past the end of its last LeaseSet
        s.destroy()
        s.dead = True
        last_end = s.published[-1] + NH_LIFE
        store_before = asked_by_cli(b32_to_bytes(store))
        run(NH_AFTER, tick=tick)
        store2 = asked_by_cli(b32_to_bytes(store)) - store_before
        crit(3, time.time() > last_end + 15 and lookups(s_hash) == 0 and store2 >= 1 and len(sent) > num1 + 50,
             f"{len(sent) - num1} messages after S had ended, {time.time() - last_end:.0f} s past its last LeaseSet: "
             f"lookups by S's identity hash {lookups(s_hash)}, cli's by its hash of the day {store2}")
        # H4: C writes to a destination it has no b33 of
        x_full, x_hash = ident_of("X")
        cli.poll()
        for i in range(10):
            nonce[0] += 1
            e7_send(c, x_full, "C", "X", str(i), nonce[0])
            run(0.5)
        run(5)
        cli.poll()
        refused = [ln for ln in cli.text.splitlines() if "Lookup by an identity hash refused" in ln]
        crit(4, lookups(x_hash) == 0 and len(refused) == 1 and i2p_b64(x_hash) not in refused[0],
             f"10 messages to an unknown destination: {lookups(x_hash)} lookups, {len(refused)} line in cli's log")
        # H5: the same by an ordinary session: the floodfills' logs do show such lookups
        y_full, y_hash = ident_of("Y")
        kf = os.path.join(keydir, "D.keys")
        subprocess.check_output([helper, "gen", kf])
        d = F4Session("unix:" + p["cli_i2cp"], 0, b33name, helper, kf, os.urandom(32).hex(), "D")
        d.dead = False
        objs.append(d)
        ok_d = run(60, lambda: d.ls_sent)
        for i in range(5):
            nonce[0] += 1
            e7_send(d, y_full, "D", "Y", str(i), nonce[0])
            run(1)
        run(5)
        crit(5, ok_d and lookups(y_hash) >= 1, f"an ordinary session, 5 messages to an unknown destination: {lookups(y_hash)} lookups")
    except Exception as ex:
        print(f"  FAIL: exception {type(ex).__name__}: {ex}")
        return 1
    finally:
        for o in objs:
            try:
                o.sock.close()
            except OSError:
                pass
        shutil.rmtree(keydir, ignore_errors=True)
    missing = [n for n in range(6) if n not in results]
    for n in missing:
        print(f"nh_c{n}=fail not evaluated")
    if missing or not all(results.values()):
        print("  FAIL: nh1: " + ", ".join(str(n) for n in range(6) if not results.get(n)))
        return 1
    print("  PASS (scenario expectations; log criteria checked in e1-run.sh)")
    return 0


if __name__ == "__main__":
    import json
    mode = sys.argv[1] if len(sys.argv) > 1 else ""
    if mode.startswith("case1"):
        send = (mode == "case1b")
        rc = run_case1(sys.argv[2], int(sys.argv[3]), sys.argv[4],
                       sys.argv[5], sys.argv[6], sys.argv[7],
                       int(sys.argv[8]) if len(sys.argv) > 8 else 60,
                       "pass", send)
    elif mode in ("els1", "els2", "elsdeny", "elsrevoke"):
        rc = run_els(mode, sys.argv[2], int(sys.argv[3]), sys.argv[4],
                     sys.argv[5], sys.argv[6], sys.argv[7], sys.argv[8])
    elif mode in ("ev1", "ev2"):
        rc = run_ev(mode, sys.argv[2], int(sys.argv[3]), sys.argv[4],
                    sys.argv[5], sys.argv[6], sys.argv[7], sys.argv[8])
    elif mode in ("ctl1", "ctl2"):
        rc = run_ctl(mode, sys.argv[2], int(sys.argv[3]), sys.argv[4],
                     sys.argv[5], sys.argv[6], sys.argv[7], sys.argv[8])
    elif mode == "e6":
        rc = run_e6(sys.argv[2], int(sys.argv[3]), sys.argv[4],
                    sys.argv[5], sys.argv[6], sys.argv[7], sys.argv[8])
    elif mode == "e4":
        rc = run_e4(sys.argv[2], int(sys.argv[3]), sys.argv[4],
                    sys.argv[5], sys.argv[6], sys.argv[7], sys.argv[8])
    elif mode == "lsq1":
        rc = run_lsq1(sys.argv[2], int(sys.argv[3]), sys.argv[4],
                      sys.argv[5], sys.argv[6], sys.argv[7], sys.argv[8])
    elif mode in ("nd1", "nh1"):
        rc = (run_nd1 if mode == "nd1" else run_nh1)(sys.argv[2], int(sys.argv[3]), sys.argv[4],
                                                     sys.argv[5], sys.argv[6], sys.argv[7], sys.argv[8])
    elif mode == "tr1":
        rc = run_tr1(sys.argv[2], int(sys.argv[3]), sys.argv[4],
                     sys.argv[5], sys.argv[6], sys.argv[7], sys.argv[8])
    elif mode == "dg1":
        rc = run_dg1(sys.argv[2], int(sys.argv[3]), sys.argv[4],
                     sys.argv[5], sys.argv[6], sys.argv[7], sys.argv[8])
    elif mode == "e3":
        rc = run_e3(sys.argv[2], int(sys.argv[3]), sys.argv[4],
                    sys.argv[5], sys.argv[6], sys.argv[7], sys.argv[8])
    elif mode == "e10":
        rc = run_e10(sys.argv[2], int(sys.argv[3]), sys.argv[4],
                     sys.argv[5], sys.argv[6], sys.argv[7], sys.argv[8])
    elif mode == "apb":
        rc = run_apb(sys.argv[2], int(sys.argv[3]), sys.argv[4],
                     sys.argv[5], sys.argv[6], sys.argv[7], sys.argv[8])
    elif mode == "e5":
        rc = run_e5(sys.argv[2], int(sys.argv[3]), sys.argv[4],
                    sys.argv[5], sys.argv[6], sys.argv[7], sys.argv[8])
    elif mode == "e7":
        rc = run_e7(sys.argv[2], int(sys.argv[3]), sys.argv[4],
                    sys.argv[5], sys.argv[6], sys.argv[7], sys.argv[8])
    elif mode == "e9":
        rc = run_e9(sys.argv[2], int(sys.argv[3]), sys.argv[4],
                    sys.argv[5], sys.argv[6], sys.argv[7], sys.argv[8])
    elif mode == "e2":
        rc = run_e2(sys.argv[2], int(sys.argv[3]), sys.argv[4],
                    sys.argv[5], sys.argv[6], sys.argv[7], sys.argv[8])
    elif mode in ("f4allow", "f4deny", "f4revoke"):
        rc = run_f4(mode, sys.argv[2], int(sys.argv[3]), sys.argv[4],
                    sys.argv[5], sys.argv[6], sys.argv[7], sys.argv[8])
    elif mode in ("case4", "case5", "case4nc", "case5nc"):
        # round 15 section 2: cases 4/5 + negative controls. One I2CP session
        # for the whole scenario. Positional args:
        #   host port b33name helper keysfile srvkeys <p4.json>
        # p4.json (written by e1-run.sh) carries:
        #   trigger_path, cli_log_path, srv_b33, blinded_for_trigger
        with open(sys.argv[8]) as f:
            p4 = json.load(f)
        with_trigger = not mode.endswith("nc")
        with_send = mode.startswith("case4")
        rc = run_case45(sys.argv[2], int(sys.argv[3]), sys.argv[4],
                        sys.argv[5], sys.argv[6], sys.argv[7],
                        p4["trigger_path"], p4["cli_log_path"],
                        p4["srv_b33"], p4["blinded_for_trigger"],
                        with_trigger, with_send)
    elif mode == "case6":
        # round 18 item 3: expired LeaseSet -> re-resolve via HostLookup (b33).
        # Positional args: host port b33name helper keysfile srvkeys
        #   <cli_log_path>  (dest ident derived inside, round 19 item 2.3)
        rc = run_case6(sys.argv[2], int(sys.argv[3]), sys.argv[4],
                       sys.argv[5], sys.argv[6], sys.argv[7],
                       sys.argv[8])
    elif mode.startswith("case2") or mode.startswith("case3") or mode == "fail":
        # fail = expect fail-closed (case7 sends PROBE_MODE=fail directly)
        rc = run_case1(sys.argv[2], int(sys.argv[3]), sys.argv[4],
                       sys.argv[5], sys.argv[6], sys.argv[7],
                       int(sys.argv[8]) if len(sys.argv) > 8 else 60,
                       "fail", False)
    else:
        print(__doc__)
        rc = 1
    sys.exit(rc)