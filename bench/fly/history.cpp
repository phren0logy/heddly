// One hot bucket with an always-current receiver and four offline copies.
#include "peer.hpp"
#include <filesystem>
#include <map>
#include <sstream>

constexpr int width = 100000 / 64, days = 180, tokens_per_day = 13;

static string token(int h) {
    int i = h % width;
    return item(i) + ":" + tag((7*i + 100 + h/width) % 1000) + ":h" + to_string(h);
}

static string_view value(int j) { return j%2 ? "0" : "1"; }

static void verify_latest(Peer& peer, int j) {
    Statement q(peer.db, "SELECT v FROM links WHERE k=?");
    require(q.get(token(j/2)) == value(j), "latest value missing");
}

static void verify_final(Peer& peer) {
    Statement q(peer.db, "SELECT v FROM links WHERE k=?");
    require(q.get("i0:t0") == "1", "seed missing");
    for (int h=0; h<days*tokens_per_day; h++)
        require(q.get(token(h)) == "0", "missing or active token");
    require(stoi(peer.scalar("SELECT count(*) FROM links")) == 5*width + days*tokens_per_day,
            "unexpected token count");
}

static void save(Peer& peer, Snapshot& snap) {
    snap.data = sqlite3_serialize(peer.db, "main", &snap.size, 0);
    require(snap.data, "could not serialize database");
}

static void checkpoint(Peer& a, int day, int edits, ostream& out) {
    Snapshot snap;
    auto t = Clock::now();
    save(a, snap);
    double save_ms = elapsed(t);
    t = Clock::now();
    Peer restarted(&snap);
    require(restarted.scalar("SELECT v FROM links WHERE k='i0:t0'") == "1", "seed missing");
    if (edits) verify_latest(restarted, edits-1);
    double load_ms = elapsed(t);
    if (day) out << ',';
    out << "{\"day\":" << day << ",\"bytes\":" << snap.size
        << ",\"save_ms\":" << save_ms << ",\"load_ms\":" << load_ms << '}';
}

static void edit(Peer& a, int start, int end) {
    Statement put(a.db, "INSERT INTO links VALUES(?,?) ON CONFLICT(k) DO UPDATE SET v=excluded.v");
    a.exec("BEGIN");
    for (int j=start; j<end; j++) put.put(token(j/2), value(j));
    a.exec("COMMIT");
}

// Emit the fields shared by the incremental and reconnect records.
static void transfer(Peer& a, Peer& b, int frontier, int start, int end, bool replay, ostream& out) {
    // The fork sends each distinct key's latest value, even for a pair of edits.
    int distinct = (end-1)/2 - start/2 + 1;
    auto t = Clock::now();
    string delta = a.delta(frontier, distinct);
    double export_ms = elapsed(t);
    t = Clock::now();
    b.apply(delta);
    verify_latest(b, end-1);
    double apply_ms = elapsed(t);
    if (replay) {
        verify_final(b);
        b.apply(delta);
        verify_final(b);
    }
    out << ",\"export_ms\":" << export_ms << ",\"apply_ms\":" << apply_ms
        << ",\"bytes\":" << delta.size() << '}';
}

struct Offline {
    int frontier;
    unique_ptr<Peer> receiver;
};

int main(int argc, char** argv) try {
    require(argc == 2 && filesystem::path(argv[1]).is_absolute() &&
            filesystem::is_directory(argv[1]) && filesystem::is_empty(argv[1]),
            "usage: ./history EMPTY_ABSOLUTE_DIR");
    Peer a, b;
    a.seed(width, 0, false);
    b.bootstrap(a, false);
    map<int, Offline> offline;
    ostringstream snapshots, batches, reconnect;
    constexpr int sizes[] = {1, 5, 20};
    int j = 0;
    for (int day=0; day<=days; day++) {
        if (day) {
            for (int i=0; i<3; i++) {
                int n = sizes[(day-1+i)%3];
                int frontier = a.version();
                auto t = Clock::now();
                edit(a, j, j+n);
                double edit_ms = elapsed(t);
                if (j) batches << ',';
                batches << "{\"day\":" << day << ",\"edits\":" << n << ",\"edit_ms\":" << edit_ms;
                transfer(a, b, frontier, j, j+n, false, batches);
                j += n;
            }
        }
        if (day==0 || day==1 || day==7 || day==30 || day==90 || day==180)
            checkpoint(a, day, j, snapshots);
        if (day==0 || day==90 || day==150 || day==173) {
            Snapshot snap;
            save(b, snap);
            offline.emplace(days-day, Offline{a.version(), make_unique<Peer>(&snap)});
        }
    }
    verify_final(a);
    verify_final(b);
    for (auto& [lag, copy] : offline) {
        if (lag != offline.begin()->first) reconnect << ',';
        reconnect << "{\"lag\":" << lag;
        transfer(a, *copy.receiver, copy.frontier, (days-lag)*2*tokens_per_day, j, true, reconnect);
    }
    cout << "{\"batches\":[" << batches.str() << "],\"snapshots\":[" << snapshots.str()
         << "],\"reconnect\":[" << reconnect.str() << "],\"verified\":true,\"peak_kib\":"
         << rss("VmHWM:") << "}\n";
} catch (const exception& e) {
    cerr << e.what() << '\n';
    return 1;
}
