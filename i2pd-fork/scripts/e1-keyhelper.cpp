// e1-keyhelper.cpp — E-1 key/b33/create-session helper (INIM, test-network only).
// Modes:
//   gen [path]              generate EdDSA+X25519 keys file (base64, one line)
//   derive <keys-file>      print derived E-1 material CSV (one line):
//                           <keys-b64>;<pub-ident-b64>;<auth_pub_b64>;<auth_priv_b64>;<b33>;<blinded_ident_b64>
//   build-session <keys-file> [options-kv]
//                           build+sign I2CP CreateSession payload, print <hex-payload>
//   build-ls2 <keys-file>   build minimal unpublished standard LS2 (store type 3,
//                           0 key sections, 0 leases) signed per LeaseSet2 rules
//                           (signature covers 0x03 || body). Print hex of the full
//                           CreateLeaseSet2 message payload minus sessionID:
//                           [0x03 storeType][LS2 body][signature][0x00 numPrivateKeys]
//   sign <keys-file> <hex>  sign hex buffer with keys' signature, print <hex-signature>
//   build-els <keys-file> <lsPriv-hex32> <leases-hex> <auth-pubs> [auth-mode] [seconds]
//                           ADR-018 stand (stand-in for the core): Encrypted LeaseSet2
//                           with per-client DH auth, built and signed here. auth-pubs:
//                           client-auth X25519 public keys, I2P base64, comma-separated,
//                           or "-". The LeaseSet key itself is added as one more entry
//                           (self entry, F-12); entries are shuffled. Prints the hex of
//                           the CreateLeaseSet2 payload minus sessionID:
//                           [0x05][Encrypted LS2][0x01][2B type 4][2B len 32][lsPriv 32]
//   box-record <keys-file> <published> <expires> <payload-bytes>
//                           F-13 stand (mode nd1): a type-5 LeaseSet as INIM's transport
//                           makes one for a slot of the request box (ADR-024): the blinded
//                           key of the UTC day of <published>, <expires> seconds, a payload
//                           of random bytes, signed with the blinded key. Prints its hex.
//
// Build: g++ -std=c++20 -I<i2pd-src>/libi2pd e1-keyhelper.cpp <i2pd-src>/libi2pd.a \
//        -lssl -lcrypto -lz -lboost_program_options -lpthread -o e1-keyhelper
#include "Identity.h"
#include "Blinding.h"
#include "Crypto.h"
#include "LeaseSet.h"
#include "Timestamp.h"
#include <random>
#include <openssl/crypto.h>
#include <openssl/rand.h>
#include <cstdio>
#include <cstring>
#include <ctime>
#include <fstream>
#include <sstream>
#include <string>
#include <vector>
#include <algorithm>

static std::string B64 (const uint8_t * p, size_t n)
{
    return i2p::data::ByteStreamToBase64 (p, n);
}

static std::string Hex (const uint8_t * p, size_t n)
{
    static const char * d = "0123456789abcdef";
    std::string r; r.reserve (n * 2);
    for (size_t i = 0; i < n; i++) { r += d[p[i] >> 4]; r += d[p[i] & 15]; }
    return r;
}

static bool Unhex (const std::string & s, std::vector<uint8_t> & out)
{
    if (s.size () % 2) return false;
    out.clear (); out.reserve (s.size () / 2);
    for (size_t i = 0; i < s.size (); i += 2)
    {
        unsigned v = 0;
        for (int k = 0; k < 2; k++)
        {
            char c = s[i + k];
            v <<= 4;
            if (c >= '0' && c <= '9') v |= c - '0';
            else if (c >= 'a' && c <= 'f') v |= c - 'a' + 10;
            else if (c >= 'A' && c <= 'F') v |= c - 'A' + 10;
            else return false;
        }
        out.push_back ((uint8_t)v);
    }
    return true;
}

static bool LoadKeys (const char * path, i2p::data::PrivateKeys & keys)
{
    // i2pd LoadPrivateKeys reads the RAW binary PrivateKeys::ToBuffer format,
    // not base64 -- see ClientContext::LoadPrivateKeys.
    std::ifstream f (path, std::ios::binary);
    if (!f.is_open ()) return false;
    f.seekg (0, std::ios::end);
    size_t len = (size_t)f.tellg ();
    f.seekg (0);
    std::vector<uint8_t> buf (len);
    f.read ((char *)buf.data (), len);
    return keys.FromBuffer (buf.data (), len) > 0;
}

int main (int argc, char * argv[])
{
    if (argc < 2) { fprintf (stderr, "usage: e1-keyhelper <mode> [...]\n"); return 1; }
    std::string mode = argv[1];

    if (mode == "gen-lskey")
    {
        // Round 15 trap 1: temporary X25519 LeaseSet key for the srv
        // destination (i2pd stores it as <b32>.4.dat: 32B public + 32B
        // private; ClientDestination::PersistTemporaryKeys format). The
        // stand is wiped per start, so this key must be generated BEFORE
        // start and copied into the stand -- never scraped from a running
        // router or its logs. Prints the public half as I2P base64 so the
        // caller can put it into peer_static_keys_b64 of keyring.json.
        std::string out = argc > 2 ? argv[2] : "/tmp/e1-keyhelper.lsd";
        i2p::crypto::X25519Keys k;
        k.GenerateKeys ();
        uint8_t priv[32];
        k.GetPrivateKey (priv);
        std::ofstream f (out, std::ios::binary);
        f.write ((const char *)k.GetPublicKey (), 32);
        f.write ((const char *)priv, 32);
        f.close ();
        printf ("pub_b64=%s\n", B64 (k.GetPublicKey (), 32).c_str ());
        OPENSSL_cleanse (priv, sizeof (priv)); // scrub stack copy
        return 0;
    }
    if (mode == "gen")
    {
        std::string out = argc > 2 ? argv[2] : "/tmp/e1-keyhelper.keys";
        auto keys = i2p::data::PrivateKeys::CreateRandomKeys (
            i2p::data::SIGNING_KEY_TYPE_EDDSA_SHA512_ED25519,
            i2p::data::CRYPTO_KEY_TYPE_ECIES_X25519_AEAD);
        // RAW binary ToBuffer format (what LoadPrivateKeys expects on disk)
        std::vector<uint8_t> buf (keys.GetFullLen ());
        size_t l = keys.ToBuffer (buf.data (), buf.size ());
        std::ofstream f (out, std::ios::binary);
        f.write ((const char *)buf.data (), l);
        printf ("%s\n", keys.ToBase64 ().c_str ());
        return 0;
    }

    if (argc < 3) { fprintf (stderr, "missing keys-file\n"); return 1; }
    i2p::data::PrivateKeys keys;
    if (!LoadKeys (argv[2], keys)) { fprintf (stderr, "bad keys file\n"); return 1; }

    if (mode == "ident")
    {
        // print b32 IdentHash (SHA256 of identity) of this keys file
        printf ("%s\n", keys.GetPublic ()->GetIdentHash ().ToBase32 ().c_str ());
        return 0;
    }

    if (mode == "build-syn")
    {
        // Streaming SYN for a NEW inbound stream to srv's server tunnel
        // (round 16: used by case4/case4nc to make srv answer, so that cli's
        // ECIES-X25519 ratchet session reaches "established" -- see
        // e1-probe.py establish_session). Layout = i2p::stream::Packet
        // (Streaming.h): [4 sendStreamID][4 receiveStreamID][4 seqn][4 ackThrough]
        // [1 nackCount][1 resendDelay][2 flags][2 optionSize][options][payload].
        // A new incoming stream MUST have sendStreamID == 0 and seqn == 0
        // (StreamingDestination::HandleNextPacket); our own stream id goes into
        // receiveStreamID. Options in i2pd order: FROM (full identity),
        // MAX_PACKET_SIZE (2), SIGNATURE. The signature covers the WHOLE packet
        // with the signature field zeroed (Stream::ProcessOptions verify).
        // Fixed in round 16: the earlier version put a non-zero id into
        // sendStreamID ("Unknown stream"), wrote 4 extra bytes after the
        // header and signed only part of the packet.
        if (argc < 4) { fprintf (stderr, "build-syn <keys> <recvStreamId-hex8> [payload-hex]\n"); return 1; }
        uint32_t recvId = (uint32_t)strtoul (argv[3], nullptr, 16);
        if (!recvId) recvId = 1;
        std::vector<uint8_t> payload;
        if (argc > 4 && !Unhex (argv[4], payload)) { fprintf (stderr, "bad payload hex\n"); return 1; }
        auto identity = keys.GetPublic ();
        std::vector<uint8_t> ident (identity->GetFullLen ());
        identity->ToBuffer (ident.data (), ident.size ());
        const uint16_t flags = 0x0001 | 0x0008 | 0x0020 | 0x0080; // SYN|SIGNATURE|FROM|MAX_PACKET_SIZE
        size_t sigLen = keys.GetSignatureLen ();
        std::vector<uint8_t> pkt;
        auto be32 = [&](uint32_t v){ pkt.push_back(v>>24); pkt.push_back(v>>16); pkt.push_back(v>>8); pkt.push_back(v); };
        auto be16 = [&](uint16_t v){ pkt.push_back(v>>8); pkt.push_back(v); };
        be32 (0);      // sendStreamID: 0 = new stream
        be32 (recvId); // receiveStreamID: ours
        be32 (0);      // seqn
        be32 (0);      // ackThrough
        pkt.push_back (0); // NACK count
        pkt.push_back (0); // resendDelay
        be16 (flags);
        be16 ((uint16_t)(ident.size () + 2 + sigLen)); // option size
        pkt.insert (pkt.end (), ident.begin (), ident.end ()); // FROM
        be16 (1730);   // MAX_PACKET_SIZE (i2pd STREAMING_MTU)
        size_t sigOffset = pkt.size ();
        pkt.resize (pkt.size () + sigLen, 0);
        pkt.insert (pkt.end (), payload.begin (), payload.end ());
        keys.Sign (pkt.data (), (int)pkt.size (), pkt.data () + sigOffset);
        printf ("%s\n", Hex (pkt.data (), pkt.size ()).c_str ());
        return 0;
    }

    if (mode == "derive")
    {
        auto identity = keys.GetPublic ();
        i2p::data::BlindedPublicKey blinded (identity, true /* clientAuth */);
        auto blindedIdent = blinded.GetIdentHash ();
        i2p::crypto::X25519Keys dh;
        dh.GenerateKeys ();
        uint8_t priv[32]; dh.GetPrivateKey (priv);
        std::vector<uint8_t> identBuf (identity->GetFullLen ());
        identity->ToBuffer (identBuf.data (), identBuf.size ());
        printf ("%s;%s;%s;%s;%s;%s\n",
            keys.ToBase64 ().c_str (),
            B64 (identBuf.data (), identBuf.size ()).c_str (),
            B64 (dh.GetPublicKey (), 32).c_str (),
            B64 (priv, 32).c_str (),
            blinded.ToB33 ().c_str (),
            B64 (blindedIdent, 32).c_str ());
        return 0;
    }

    if (mode == "storehash")
    {
        // E-1 case 6 (matrix round 18, step 5): daily store hash of this
        // destination's Encrypted LeaseSet2, i.e. the key a client looks up
        // at the floodfills. Same code path as the router:
        // BlindedPublicKey::GetStoreHash (date). The blinded key rotates at
        // 00:00 UTC, so the caller passes the UTC date of the lookup it
        // checks (argv[3], YYYYMMDD); without it the current UTC date is used.
        // Prints the store hash in base32 (as i2pd logs Store requests).
        const char * date = nullptr;
        if (argc >= 4)
        {
            std::string d = argv[3];
            if (d.size () != 8 || d.find_first_not_of ("0123456789") != std::string::npos)
            {
                fprintf (stderr, "bad date '%s' (expected YYYYMMDD, UTC)\n", argv[3]);
                return 1;
            }
            date = argv[3];
        }
        i2p::data::BlindedPublicKey blinded (keys.GetPublic (), true /* clientAuth */);
        printf ("%s\n", blinded.GetStoreHash (date).ToBase32 ().c_str ());
        return 0;
    }

    if (mode == "box-record")
    {
        if (argc < 6) { fprintf (stderr, "box-record: <keys-file> <published> <expires> <payload-bytes>\n"); return 1; }
        uint32_t published = (uint32_t)strtoul (argv[3], nullptr, 10);
        uint16_t expires = (uint16_t)atoi (argv[4]);
        size_t payload = (size_t)atoi (argv[5]);
        char date[9];
        i2p::util::GetDateString (published, date);
        i2p::data::BlindedPublicKey blinded (keys.GetPublic (), true);
        uint8_t blindedPriv[64], blindedPub[128];
        if (blinded.BlindPrivateKey (keys.GetSigningPrivateKey (), date, blindedPriv, blindedPub) != 32)
        {
            fprintf (stderr, "box-record: EdDSA keys expected\n"); return 1;
        }
        std::vector<uint8_t> r (1, i2p::data::NETDB_STORE_TYPE_ENCRYPTED_LEASESET2); // signed with the type before it
        auto put16 = [&r](uint16_t v) { r.push_back (v >> 8); r.push_back (v); };
        put16 (blinded.GetBlindedSigType ());
        r.insert (r.end (), blindedPub, blindedPub + 32);
        put16 (published >> 16); put16 (published);
        put16 (expires); put16 (0); put16 (payload); // no flags
        size_t at = r.size ();
        r.resize (at + payload + 64);
        RAND_bytes (r.data () + at, payload);
        std::unique_ptr<i2p::crypto::Signer> signer (i2p::data::PrivateKeys::CreateSigner (blinded.GetBlindedSigType (), blindedPriv));
        signer->Sign (r.data (), at + payload, r.data () + at + payload);
        OPENSSL_cleanse (blindedPriv, sizeof (blindedPriv));
        printf ("%s\n", Hex (r.data () + 1, r.size () - 1).c_str ());
        return 0;
    }

    if (mode == "sign")
    {
        if (argc < 4) { fprintf (stderr, "missing hex\n"); return 1; }
        std::vector<uint8_t> buf;
        if (!Unhex (argv[3], buf)) { fprintf (stderr, "bad hex\n"); return 1; }
        std::vector<uint8_t> sig (keys.GetSignatureLen ());
        keys.Sign (buf.data (), buf.size (), sig.data ());
        printf ("%s\n", Hex (sig.data (), sig.size ()).c_str ());
        return 0;
    }

    if (mode == "build-ls2")
    {
        // Standard LS2 (store type 3) for the E-1 probe session. Round 10 (item
        // 2.1): includes an ECIES-X25519 encryption key section (type 4, 32 B)
        // so the probe's destination advertises compatible crypto (otherwise
        // the router downgrades routing to ElGamal and the ECIES-only server
        // rejects the garlic message). Wheels: [identity][published 4B]
        // [expires 2B][flags 2B=0x0002 unpublished][propsLen 2B=0]
        // [numKeySections 1B=1][2B keyType=4][2B keyLen=32][pub 32B]
        // [numLeases 1B=0]; signature covers 0x03||body.
        // CreateLeaseSet2 tail after the LS2 blob: [numPrivateKeys=1]
        // [2B keyType=4][2B keyLen=32][priv 32B] (I2CP.cpp:880-905).
        // Round 16: optional args [dhPriv-hex32 [leases-hex]] (cases 4/5).
        // dhPriv keeps the probe's LeaseSet key STABLE across lease refreshes
        // (a new key per RequestVariableLeaseSet would change cli's ratchet
        // static key mid-session); leases-hex = the router's leases from
        // RequestVariableLeaseSet (LeaseSet1 format, 44 B each: gateway 32,
        // tunnelID 4, end ms 8), converted to Lease2 (end in seconds). Without
        // leases the LS is unroutable: srv rejects it ("New remote LeaseSet
        // failed") and cannot answer -- cases 1-3 never needed an answer.
        i2p::crypto::X25519Keys dh;
        uint8_t dhPriv[32];
        std::vector<uint8_t> privIn, leasesIn;
        if (argc > 3 && Unhex (argv[3], privIn) && privIn.size () == 32)
        {
            memcpy (dhPriv, privIn.data (), 32);
            OPENSSL_cleanse (privIn.data (), privIn.size ());
            dh.SetPrivateKey (dhPriv, true);
        }
        else
        {
            dh.GenerateKeys ();
            dh.GetPrivateKey (dhPriv);
        }
        if (argc > 4 && (!Unhex (argv[4], leasesIn) || leasesIn.size () % 44))
        {
            fprintf (stderr, "build-ls2: leases must be n*44 bytes\n"); return 1;
        }
        size_t numLeases = leasesIn.size () / 44;
        if (numLeases > 16) numLeases = 16;
        auto identity = keys.GetPublic ();
        uint32_t published = (uint32_t)time (nullptr);
        uint16_t expires = 600;
        for (size_t i = 0; i < numLeases; i++)
        {
            const uint8_t * l = leasesIn.data () + i*44;
            uint64_t endMs = 0;
            for (int k = 0; k < 8; k++) endMs = (endMs << 8) | l[36 + k];
            uint64_t endS = endMs / 1000;
            if (endS > published && endS - published > expires)
                expires = (uint16_t)std::min<uint64_t> (endS - published, 65535);
        }
        uint16_t flags = 0x0002; // LEASESET2_FLAG_UNPUBLISHED_LEASESET
        std::vector<uint8_t> body (identity->GetFullLen ());
        identity->ToBuffer (body.data (), body.size ());
        body.push_back ((uint8_t)(published >> 24));
        body.push_back ((uint8_t)(published >> 16));
        body.push_back ((uint8_t)(published >> 8));
        body.push_back ((uint8_t)published);
        body.push_back ((uint8_t)(expires >> 8));
        body.push_back ((uint8_t)expires);
        body.push_back ((uint8_t)(flags >> 8));
        body.push_back ((uint8_t)flags);
        body.push_back (0); body.push_back (0); // properties len
        body.push_back (1);                      // num key sections
        body.push_back (0); body.push_back (4);  // key type ECIES-X25519=4
        body.push_back (0); body.push_back (32); // key len
        body.insert (body.end (), dh.GetPublicKey (), dh.GetPublicKey () + 32);
        body.push_back ((uint8_t)numLeases); // num leases (Lease2: gw 32, tid 4, end s 4)
        for (size_t i = 0; i < numLeases; i++)
        {
            const uint8_t * l = leasesIn.data () + i*44;
            body.insert (body.end (), l, l + 36);
            uint64_t endMs = 0;
            for (int k = 0; k < 8; k++) endMs = (endMs << 8) | l[36 + k];
            uint32_t endS = (uint32_t)(endMs / 1000);
            body.push_back ((uint8_t)(endS >> 24)); body.push_back ((uint8_t)(endS >> 16));
            body.push_back ((uint8_t)(endS >> 8));  body.push_back ((uint8_t)endS);
        }
        std::vector<uint8_t> signbuf;
        signbuf.push_back (0x03);
        signbuf.insert (signbuf.end (), body.begin (), body.end ());
        std::vector<uint8_t> sig (keys.GetSignatureLen ());
        keys.Sign (signbuf.data (), (int)signbuf.size (), sig.data ());
        std::vector<uint8_t> msg;
        msg.push_back (0x03); // storeType field of CreateLeaseSet2 payload
        msg.insert (msg.end (), body.begin (), body.end ());
        msg.insert (msg.end (), sig.begin (), sig.end ());
        msg.push_back (1);                       // numPrivateKeys
        msg.push_back (0); msg.push_back (4);    // keyType ECIES-X25519
        msg.push_back (0); msg.push_back (32);   // keyLen
        msg.insert (msg.end (), dhPriv, dhPriv + 32);
        OPENSSL_cleanse (dhPriv, sizeof (dhPriv));
        printf ("%s\n", Hex (msg.data (), msg.size ()).c_str ());
        return 0;
    }

    if (mode == "build-els")
    {
        // optional 7th argument (Appendix B stand mode apb): dh (default), none, psk (two random
        // pre-shared keys), psk-self (the LeaseSet private key itself is one of them).
        // optional 8th argument (stand mode nh1): the LeaseSet and its leases end after so many seconds
        if (argc < 6) { fprintf (stderr, "build-els: <keys-file> <lsPriv-hex32> <leases-hex> <auth-pubs|-> [dh|none|psk|psk-self] [seconds]\n"); return 1; }
        std::string authMode = argc > 6 ? argv[6] : "dh";
        if (authMode != "dh" && authMode != "none" && authMode != "psk" && authMode != "psk-self")
        {
            fprintf (stderr, "build-els: auth mode must be dh, none, psk or psk-self\n"); return 1;
        }
        std::vector<uint8_t> privIn, leasesIn;
        if (!Unhex (argv[3], privIn) || privIn.size () != 32) { fprintf (stderr, "build-els: lsPriv must be 32 bytes hex\n"); return 1; }
        std::string leasesArg = argv[4];
        if (leasesArg != "-" && (!Unhex (leasesArg, leasesIn) || leasesIn.size () % 44))
        {
            fprintf (stderr, "build-els: leases must be n*44 bytes\n"); return 1;
        }
        i2p::crypto::X25519Keys dh;
        dh.SetPrivateKey (privIn.data (), true);
        auto authKeys = std::make_shared<std::vector<i2p::data::AuthPublicKey> > ();
        std::string pubs = argv[5];
        if (pubs != "-")
        {
            std::stringstream ss (pubs);
            std::string b64;
            while (std::getline (ss, b64, ','))
            {
                if (b64.empty ()) continue;
                i2p::data::AuthPublicKey k;
                if (i2p::data::Base64ToByteStream (b64, k, 32) != 32) { fprintf (stderr, "build-els: bad auth pub\n"); return 1; }
                authKeys->push_back (k);
            }
        }
        i2p::data::AuthPublicKey self;
        memcpy (self, dh.GetPublicKey (), 32);
        authKeys->push_back (self); // F-12 self entry: the router reads the inner layer with the LeaseSet key
        int authType = i2p::data::ENCRYPTED_LEASESET_AUTH_TYPE_DH;
        if (authMode == "none")
        {
            authType = i2p::data::ENCRYPTED_LEASESET_AUTH_TYPE_NONE;
            authKeys->clear ();
        }
        else if (authMode == "psk" || authMode == "psk-self")
        {
            authType = i2p::data::ENCRYPTED_LEASESET_AUTH_TYPE_PSK;
            authKeys->clear ();
            for (int i = 0; i < 2; i++)
            {
                i2p::data::AuthPublicKey k;
                RAND_bytes (k, 32);
                authKeys->push_back (k);
            }
            if (authMode == "psk-self")
                memcpy ((*authKeys)[0], privIn.data (), 32); // the router's own secret for this session
        }
        std::random_device rd;
        std::mt19937 rng (rd ());
        std::shuffle (authKeys->begin (), authKeys->end (), rng); // no fixed position for the self entry
        // inner standard LS2: published-encrypted flag, one ECIES-X25519 key section, leases
        size_t numLeases = std::min<size_t> (leasesIn.size () / 44, 16);
        auto identity = keys.GetPublic ();
        uint32_t published = (uint32_t)i2p::util::GetSecondsSinceEpoch ();
        uint32_t expires = 600;
        for (size_t i = 0; i < numLeases; i++)
        {
            const uint8_t * l = leasesIn.data () + i*44;
            uint64_t endMs = 0;
            for (int k = 0; k < 8; k++) endMs = (endMs << 8) | l[36 + k];
            uint64_t endS = endMs / 1000;
            if (endS > published && endS - published > expires) expires = (uint32_t)std::min<uint64_t> (endS - published, 65535);
        }
        uint32_t limit = argc > 7 ? (uint32_t)atoi (argv[7]) : 0;
        if (limit && limit < expires) expires = limit;
        std::vector<uint8_t> body (identity->GetFullLen ());
        identity->ToBuffer (body.data (), body.size ());
        auto put16 = [&body](uint16_t v) { body.push_back (v >> 8); body.push_back (v); };
        auto put32 = [&put16](uint32_t v) { put16 (v >> 16); put16 (v); };
        put32 (published); put16 ((uint16_t)expires);
        put16 (i2p::data::LEASESET2_FLAG_PUBLISHED_ENCRYPTED); put16 (0); // flags, properties len
        body.push_back (1); put16 (i2p::data::CRYPTO_KEY_TYPE_ECIES_X25519_AEAD); put16 (32);
        body.insert (body.end (), dh.GetPublicKey (), dh.GetPublicKey () + 32);
        body.push_back ((uint8_t)numLeases);
        for (size_t i = 0; i < numLeases; i++)
        {
            const uint8_t * l = leasesIn.data () + i*44;
            body.insert (body.end (), l, l + 36);
            uint64_t endMs = 0;
            for (int k = 0; k < 8; k++) endMs = (endMs << 8) | l[36 + k];
            uint32_t endS = (uint32_t)(endMs / 1000);
            put32 (limit ? std::min (endS, published + limit) : endS);
        }
        std::vector<uint8_t> signbuf (1, i2p::data::NETDB_STORE_TYPE_STANDARD_LEASESET2);
        signbuf.insert (signbuf.end (), body.begin (), body.end ());
        std::vector<uint8_t> sig (keys.GetSignatureLen ());
        keys.Sign (signbuf.data (), signbuf.size (), sig.data ());
        body.insert (body.end (), sig.begin (), sig.end ());
        auto inner = std::make_shared<i2p::data::LocalLeaseSet2> (i2p::data::NETDB_STORE_TYPE_STANDARD_LEASESET2,
            identity, body.data (), body.size ());
        inner->SetExpirationTime ((uint64_t)(published + expires) * 1000LL);
        i2p::data::LocalEncryptedLeaseSet2 els (inner, keys, authType, authType ? authKeys : nullptr);
        std::vector<uint8_t> msg (1, i2p::data::NETDB_STORE_TYPE_ENCRYPTED_LEASESET2);
        msg.insert (msg.end (), els.GetBuffer (), els.GetBuffer () + els.GetBufferLen ());
        msg.push_back (1);                       // numPrivateKeys
        msg.push_back (0); msg.push_back (4);    // keyType ECIES-X25519
        msg.push_back (0); msg.push_back (32);   // keyLen
        msg.insert (msg.end (), privIn.begin (), privIn.end ());
        OPENSSL_cleanse (privIn.data (), privIn.size ());
        printf ("%s\n", Hex (msg.data (), msg.size ()).c_str ());
        OPENSSL_cleanse (msg.data (), msg.size ());
        return 0;
    }

    if (mode == "build-session")
    {
        std::string opts = argc > 3 ? argv[3] : "";
        auto identity = keys.GetPublic ();
        std::vector<uint8_t> obj (identity->GetFullLen ());
        identity->ToBuffer (obj.data (), obj.size ());
        // options:  2-byte size, then "key\\0=value;" pairs
        std::vector<uint8_t> optbuf;
        if (!opts.empty ())
        {
            std::stringstream ss (opts);
            std::string kv;
            while (std::getline (ss, kv, ';'))
            {
                if (kv.empty ()) continue;
                // Mapping wire format: [1B keylen]key[=][1B vallen]value[;] ---
                // see Mapping::ExtractString/FromBuffer (i2pd/util.cpp).
                auto eq = kv.find ('=');
                if (eq == std::string::npos) continue;
                std::string k = kv.substr (0, eq), v = kv.substr (eq + 1);
                optbuf.push_back ((uint8_t)k.size ());
                optbuf.insert (optbuf.end (), k.begin (), k.end ());
                optbuf.push_back ('=');
                optbuf.push_back ((uint8_t)v.size ());
                optbuf.insert (optbuf.end (), v.begin (), v.end ());
                optbuf.push_back (';');
            }
        }
        std::vector<uint8_t> full;
        full.insert (full.end (), obj.begin (), obj.end ());
        full.push_back ((uint8_t)(optbuf.size () >> 8));
        full.push_back ((uint8_t)(optbuf.size () & 0xFF));
        full.insert (full.end (), optbuf.begin (), optbuf.end ());
        // 8-byte date (now)
        for (int i = 0; i < 8; i++) full.push_back (0); // date tampered later if desired; zero ok
        std::vector<uint8_t> sig (keys.GetSignatureLen ());
        keys.Sign (full.data (), full.size (), sig.data ());
        full.insert (full.end (), sig.begin (), sig.end ());
        printf ("%s\n", Hex (full.data (), full.size ()).c_str ());
        return 0;
    }

    fprintf (stderr, "unknown mode %s\n", mode.c_str ());
    return 1;
}