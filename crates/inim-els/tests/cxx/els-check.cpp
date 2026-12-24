// els-check.cpp — i2pd's own Encrypted LeaseSet2 code as the reference for the
// Rust builder `inim-els` (Phase 4 WP2, ADR-018 C-1 … C-3, C-7). Test-only; it
// links the fork's libi2pd.a and reads nothing but its arguments and keys file.
//
// Modes (every output line is "<name> <value>"):
//   x25519pub - <priv-hex32>
//       pub (i2pd's X25519 public key of a private key).
//   blind <keys-file> <YYYYMMDD>
//       blinded_pub, blinded_priv, subcredential (BlindedPublicKey::BlindPrivateKey,
//       GetBlindedKey, GetSubcredential), store_hash (GetStoreHash), b33.
//   build <keys-file> <ls-priv-hex32> <published> <leases-hex|-> <auth-pubs-hex,...> <rand-hex>
//       Builds the inner LS2 (flag published-encrypted, one ECIES-X25519 key,
//       the leases as given, expires = min(last lease end, next 00:00 UTC) -
//       published, or min(600, next 00:00 UTC - published) without leases)
//       and i2pd's LocalEncryptedLeaseSet2 over it with DH client auth for the
//       auth keys in the order given. The clock is set to <published>; every
//       random byte i2pd draws comes from <rand-hex> (an OpenSSL RAND_METHOD):
//       outer salt 32, auth cookie 32, ephemeral key 32, inner salt 32,
//       RedDSA nonce seed 80. Prints published, expires, inner (store type 3 +
//       LS2), els (store type 5 + LS2), store_hash, rand_used.
//   open <keys-file> <els-hex> <client-priv-hex32>
//       i2pd's client path (LeaseSet2 with the blinded key and the client's
//       secret): valid 0/1, inner (store type + LS2) when valid.
//   f12 <keys-file> <els-hex> <ls-priv-hex32>
//       the fork's F-12 check (LocalEncryptedLeaseSet2 from I2CP, DH client
//       auth required): accepted 0/1, error, store_hash.
//   record <keys-file> <YYYYMMDD> <record-hex>
//       a record of the request box (ADR-024): signature 0/1 as i2pd checks
//       it without a key, blinded 0/1 (its key is the one of <keys-file> on
//       that day), store_hash, published, expires, payload (i2pd's HKDF and
//       ChaCha20 over the outer ciphertext).
// <els-hex> starts with the store type byte 5; <record-hex> is without it.
//
// Build: g++ -std=c++20 -I<i2pd-src>/libi2pd els-check.cpp <i2pd-src>/libi2pd.a \
//        -lssl -lcrypto -lz -lboost_program_options -lpthread -o els-check
#define OPENSSL_SUPPRESS_DEPRECATED // RAND_METHOD: the one way to feed i2pd's RAND_bytes
#include "Identity.h"
#include "Blinding.h"
#include "Crypto.h"
#include "LeaseSet.h"
#include "Timestamp.h"
#include <openssl/rand.h>
#include <cstdio>
#include <cstring>
#include <fstream>
#include <sstream>
#include <string>
#include <vector>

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
    std::ifstream f (path, std::ios::binary);
    if (!f.is_open ()) return false;
    std::vector<uint8_t> buf ((std::istreambuf_iterator<char> (f)), std::istreambuf_iterator<char> ());
    return !buf.empty () && keys.FromBuffer (buf.data (), buf.size ()) > 0;
}

// ---- injected randomness ----
static std::vector<uint8_t> g_Rand;
static size_t g_RandUsed = 0;
static bool g_RandShort = false;

static int InjectedBytes (unsigned char * buf, int num)
{
    if (num < 0 || g_RandUsed + (size_t)num > g_Rand.size ()) { g_RandShort = true; return 0; }
    memcpy (buf, g_Rand.data () + g_RandUsed, num);
    g_RandUsed += num;
    return 1;
}
static int InjectedStatus () { return 1; }
static RAND_METHOD g_Method = { nullptr, InjectedBytes, nullptr, nullptr, InjectedBytes, InjectedStatus };

static void PutBE (std::vector<uint8_t> & v, uint64_t x, int n)
{
    for (int i = n - 1; i >= 0; i--) v.push_back ((uint8_t)(x >> (8 * i)));
}

int main (int argc, char * argv[])
{
    if (argc < 2) { fprintf (stderr, "usage: els-check blind|build|open|f12 ...\n"); return 2; }
    std::string mode = argv[1];
    i2p::crypto::InitCrypto (false);
    if (mode == "x25519pub" && argc == 4)
    {
        std::vector<uint8_t> priv;
        if (!Unhex (argv[3], priv) || priv.size () != 32) { fprintf (stderr, "els-check: key\n"); return 2; }
        i2p::crypto::X25519Keys k;
        k.SetPrivateKey (priv.data (), true);
        printf ("pub %s\n", Hex (k.GetPublicKey (), 32).c_str ());
        return 0;
    }
    i2p::data::PrivateKeys keys;
    if (argc < 3 || !LoadKeys (argv[2], keys)) { fprintf (stderr, "els-check: cannot load keys\n"); return 2; }
    auto identity = keys.GetPublic ();
    auto blindedKey = std::make_shared<i2p::data::BlindedPublicKey> (identity, true);

    if (mode == "blind" && argc == 4 && strlen (argv[3]) == 8)
    {
        const char * date = argv[3];
        uint8_t priv[64], pub[128], pub2[128], sub[32];
        size_t n = blindedKey->BlindPrivateKey (keys.GetSigningPrivateKey (), date, priv, pub);
        size_t n2 = blindedKey->GetBlindedKey (date, pub2);
        if (n != 32 || n2 != 32 || memcmp (pub, pub2, 32)) { fprintf (stderr, "els-check: blinding disagrees\n"); return 1; }
        blindedKey->GetSubcredential (pub, 32, sub);
        auto sh = blindedKey->GetStoreHash (date);
        printf ("blinded_pub %s\nblinded_priv %s\nsubcredential %s\nstore_hash %s\nb33 %s\n",
            Hex (pub, 32).c_str (), Hex (priv, 32).c_str (), Hex (sub, 32).c_str (),
            Hex (sh, 32).c_str (), blindedKey->ToB33 ().c_str ());
        return 0;
    }

    if (mode == "build" && argc == 8)
    {
        std::vector<uint8_t> lsPriv, leases, rnd;
        if (!Unhex (argv[3], lsPriv) || lsPriv.size () != 32) { fprintf (stderr, "els-check: ls-priv\n"); return 2; }
        uint64_t published = strtoull (argv[4], nullptr, 10);
        std::string la = argv[5];
        if (la != "-" && (!Unhex (la, leases) || leases.size () % 44)) { fprintf (stderr, "els-check: leases\n"); return 2; }
        auto authKeys = std::make_shared<std::vector<i2p::data::AuthPublicKey> > ();
        std::stringstream ss (argv[6]);
        std::string h;
        while (std::getline (ss, h, ','))
        {
            std::vector<uint8_t> k;
            if (!Unhex (h, k) || k.size () != 32) { fprintf (stderr, "els-check: auth key\n"); return 2; }
            i2p::data::AuthPublicKey a; memcpy (a, k.data (), 32); authKeys->push_back (a);
        }
        if (!Unhex (argv[7], g_Rand)) { fprintf (stderr, "els-check: rand\n"); return 2; }
        i2p::crypto::X25519Keys dh (lsPriv.data (), nullptr);
        // inner LS2 as the core builds it (ADR-018 C-1, C-3)
        uint64_t nextMidnight = (published / 86400 + 1) * 86400;
        uint64_t lastEnd = 0;
        size_t numLeases = leases.size () / 44;
        for (size_t i = 0; i < numLeases; i++)
        {
            uint64_t endMs = 0;
            for (int k = 0; k < 8; k++) endMs = (endMs << 8) | leases[i * 44 + 36 + k];
            lastEnd = std::max<uint64_t> (lastEnd, endMs / 1000);
        }
        uint64_t until = numLeases ? std::min (lastEnd, nextMidnight) : std::min (published + 600, nextMidnight);
        if (until <= published) { fprintf (stderr, "els-check: no time left\n"); return 2; }
        uint64_t expires = until - published;
        std::vector<uint8_t> body (identity->GetFullLen ());
        identity->ToBuffer (body.data (), body.size ());
        PutBE (body, published, 4); PutBE (body, expires, 2);
        PutBE (body, i2p::data::LEASESET2_FLAG_PUBLISHED_ENCRYPTED, 2); PutBE (body, 0, 2);
        body.push_back (1); PutBE (body, i2p::data::CRYPTO_KEY_TYPE_ECIES_X25519_AEAD, 2); PutBE (body, 32, 2);
        body.insert (body.end (), dh.GetPublicKey (), dh.GetPublicKey () + 32);
        body.push_back ((uint8_t)numLeases);
        for (size_t i = 0; i < numLeases; i++)
        {
            const uint8_t * l = leases.data () + i * 44;
            body.insert (body.end (), l, l + 36);
            uint64_t endMs = 0;
            for (int k = 0; k < 8; k++) endMs = (endMs << 8) | l[36 + k];
            PutBE (body, endMs / 1000, 4);
        }
        std::vector<uint8_t> signbuf (1, i2p::data::NETDB_STORE_TYPE_STANDARD_LEASESET2);
        signbuf.insert (signbuf.end (), body.begin (), body.end ());
        std::vector<uint8_t> sig (keys.GetSignatureLen ());
        keys.Sign (signbuf.data (), signbuf.size (), sig.data ());
        body.insert (body.end (), sig.begin (), sig.end ());
        auto inner = std::make_shared<i2p::data::LocalLeaseSet2> (i2p::data::NETDB_STORE_TYPE_STANDARD_LEASESET2,
            identity, body.data (), body.size ());
        inner->SetExpirationTime ((published + expires) * 1000);
        // i2pd's builder reads the clock once: set it to 'published' (retry across a second boundary)
        for (int attempt = 0; attempt < 3; attempt++)
        {
            i2p::util::AdjustTimeOffset ((int64_t)published - (int64_t)i2p::util::GetSecondsSinceEpoch ());
            g_RandUsed = 0; g_RandShort = false;
            RAND_set_rand_method (&g_Method);
            i2p::data::LocalEncryptedLeaseSet2 els (inner, keys, i2p::data::ENCRYPTED_LEASESET_AUTH_TYPE_DH, authKeys);
            RAND_set_rand_method (nullptr);
            const uint8_t * b = els.GetBuffer ();
            uint32_t outerPub = ((uint32_t)b[34] << 24) | ((uint32_t)b[35] << 16) | ((uint32_t)b[36] << 8) | b[37];
            if (outerPub != published) continue;
            if (g_RandShort) { fprintf (stderr, "els-check: i2pd drew more random bytes than given\n"); return 1; }
            std::vector<uint8_t> out (1, i2p::data::NETDB_STORE_TYPE_ENCRYPTED_LEASESET2);
            out.insert (out.end (), b, b + els.GetBufferLen ());
            uint16_t outerExpires = ((uint16_t)b[38] << 8) | b[39];
            printf ("published %llu\nexpires %u\ninner 03%s\nels %s\nstore_hash %s\nrand_used %zu\n",
                (unsigned long long)published, (unsigned)outerExpires, Hex (body.data (), body.size ()).c_str (),
                Hex (out.data (), out.size ()).c_str (), Hex (els.GetStoreHash (), 32).c_str (), g_RandUsed);
            return 0;
        }
        fprintf (stderr, "els-check: clock moved across a second three times\n");
        return 1;
    }

    if ((mode == "open" || mode == "f12") && argc == 5)
    {
        std::vector<uint8_t> els, priv;
        if (!Unhex (argv[3], els) || els.size () < 2 || els[0] != i2p::data::NETDB_STORE_TYPE_ENCRYPTED_LEASESET2)
        {
            fprintf (stderr, "els-check: els\n"); return 2;
        }
        if (!Unhex (argv[4], priv) || priv.size () != 32) { fprintf (stderr, "els-check: key\n"); return 2; }
        if (mode == "open")
        {
            i2p::data::LeaseSet2 ls (els.data () + 1, els.size () - 1, blindedKey, nullptr, priv.data ());
            printf ("valid %d\n", ls.IsValid () ? 1 : 0);
            if (ls.IsValid ())
                printf ("inner %02x%s\n", ls.GetStoreType (), Hex (ls.GetBuffer (), ls.GetBufferLen ()).c_str ());
            return 0;
        }
        std::string error;
        i2p::data::LocalEncryptedLeaseSet2 ls (identity, els.data () + 1, els.size () - 1, priv.data (), true, error);
        printf ("accepted %d\nerror %s\nstore_hash %s\n", ls.IsAccepted () ? 1 : 0,
            error.empty () ? "-" : error.c_str (), Hex (ls.GetStoreHash (), 32).c_str ());
        return 0;
    }

    if (mode == "record" && argc == 5 && strlen (argv[3]) == 8)
    {
        std::vector<uint8_t> r;
        if (!Unhex (argv[4], r) || r.size () < 44 + 32 + 64) { fprintf (stderr, "els-check: record\n"); return 2; }
        i2p::data::LeaseSet2 ls (i2p::data::NETDB_STORE_TYPE_ENCRYPTED_LEASESET2, r.data (), r.size (), false);
        uint8_t pub[128], sub[36], k[64];
        blindedKey->GetBlindedKey (argv[3], pub);
        blindedKey->GetSubcredential (pub, 32, sub);
        memcpy (sub + 32, r.data () + 34, 4);
        size_t len = ((size_t)r[42] << 8) | r[43];
        if (len < 32 || 44 + len + 64 != r.size ()) { fprintf (stderr, "els-check: length\n"); return 2; }
        i2p::crypto::HKDF (r.data () + 44, sub, 36, "ELS2_L1K", k);
        std::vector<uint8_t> payload (len - 32);
        i2p::crypto::ChaCha20 (r.data () + 76, payload.size (), k, k + 32, payload.data ());
        printf ("signature %d\nblinded %d\nstore_hash %s\npublished %u\nexpires %u\npayload %s\n",
            ls.IsValid () ? 1 : 0, memcmp (pub, r.data () + 2, 32) ? 0 : 1,
            Hex (blindedKey->GetStoreHash (argv[3]), 32).c_str (),
            ((unsigned)r[34] << 24) | ((unsigned)r[35] << 16) | ((unsigned)r[36] << 8) | r[37],
            ((unsigned)r[38] << 8) | r[39], Hex (payload.data (), payload.size ()).c_str ());
        return 0;
    }
    fprintf (stderr, "els-check: bad arguments\n");
    return 2;
}
