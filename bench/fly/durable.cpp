// Synthetic snapshots only. The parent stores each generation in one SQLite transaction.
#include "peer.hpp"
#include <filesystem>
#include <sstream>

namespace fs = std::filesystem;
constexpr int width = 1562;

static string token(int bucket, int day, char side) {
    return item((bucket - 1) * width + day) + ":t900:" + side;
}

static fs::path file(const fs::path& dir, string prefix, int bucket) {
    return dir / (prefix + "." + to_string(bucket));
}

static string read_bytes(const fs::path& path) {
    ifstream in(path, ios::binary | ios::ate);
    auto n = in.tellg();
    require(n > 0, "missing or empty input");
    string data(n, '\0');
    in.seekg(0);
    in.read(data.data(), n);
    require(in.good(), "read failed");
    return data;
}

static void write_bytes(const fs::path& path, string_view bytes) {
    ofstream out(path, ios::binary);
    out.write(bytes.data(), bytes.size());
    out.close();
    require(out.good(), "write failed");
}

static void save(Peer& peer, const fs::path& path) {
    Snapshot image;
    image.data = sqlite3_serialize(peer.db, "main", &image.size, 0);
    require(image.data, "serialize failed");
    write_bytes(path, {reinterpret_cast<char*>(image.data), static_cast<size_t>(image.size)});
}

static unique_ptr<Peer> load(const fs::path& path) {
    auto data = read_bytes(path);
    Snapshot image;
    image.size = data.size();
    image.data = static_cast<unsigned char*>(sqlite3_malloc64(image.size));
    require(image.data, "snapshot allocation failed");
    memcpy(image.data, data.data(), data.size());
    return make_unique<Peer>(&image);
}

static void offline(Peer& p, const fs::path& dir, int bucket, char side) {
    const string id(1, side);
    int before = p.version();
    if (bucket == 0) {
        p.exec(side == 'a' ? "UPDATE tags SET v='home' WHERE k='t0'"
                           : "UPDATE tags SET v='renovation' WHERE k='t0'");
        write_bytes(file(dir, id + "1", bucket), p.delta(before, 1));
    } else {
        Statement add(p.db, "INSERT INTO links VALUES(?,?)");
        for (int day = 0; day < 90; day++) {
            p.exec("BEGIN");
            add.put(token(bucket, day, side), "1");
            if (day == 0 && bucket == 1) {
                if (side == 'a')
                    p.exec("UPDATE links SET v='0' WHERE k='i0:t0'");
                else
                    add.put("i0:t0:b", "1");
            }
            p.exec("COMMIT");
        }
        write_bytes(file(dir, id + "1", bucket), p.delta(before, 90 + (bucket == 1)));
        // This write misses the first outgoing transfer and must survive the incoming one.
        int sent = p.version();
        add.put(token(bucket, 90, side), "1");
        write_bytes(file(dir, id + "2", bucket), p.delta(sent, 1));
    }
    save(p, file(dir, id + "0", bucket));
}

static void prepare(const fs::path& dir) {
    for (int bucket = 0; bucket <= 2; bucket++) {
        Peer a, b;
        a.seed(bucket * width, bucket ? (bucket - 1) * width : 0, bucket == 0);
        b.bootstrap(a, false);
        offline(a, dir, bucket, 'a');
        offline(b, dir, bucket, 'b');
    }
    cout << R"({"ok":true})" << '\n';
}

static void merge(const fs::path& dir, char side, int stage) {
    require((stage >= 1 && stage <= 3) || (stage == 4 && side == 'a') ||
                (stage == 5 && side == 'b'),
            "invalid merge");
    const string other(side == 'a' ? "b" : "a");
    auto start = Clock::now();
    for (int bucket = 0; bucket <= 2; bucket++) {
        auto p = load(file(dir, "input", bucket));
        if (stage == 1 || stage == 3)
            p->apply(read_bytes(file(dir, other + "1", bucket)));
        if (bucket && (stage == 2 || stage == 3))
            p->apply(read_bytes(file(dir, other + "2", bucket)));
        if (bucket < 2 && stage == 4) {
            int before = p->version();
            p->exec(bucket ? "UPDATE links SET v='0' WHERE k='i0:t0:b'"
                           : "UPDATE tags SET v='resolved' WHERE k='t0'");
            write_bytes(file(dir, "r", bucket), p->delta(before, 1));
        }
        if (bucket < 2 && stage == 5)
            p->apply(read_bytes(file(dir, "r", bucket)));
        save(*p, file(dir, "output", bucket));
    }
    double ms = elapsed(start);
    cout << R"({"ok":true,"merge_ms":)" << ms << "}\n";
}

static void verify(const fs::path& dir, char side, int stage) {
    auto cat = load(file(dir, "input", 0));
    string name = cat->label();
    if (stage == 0)
        require(name == (side == 'a' ? "home" : "renovation"), "wrong local name");
    else if (stage <= 3)
        require(name == "home" || name == "renovation", "wrong winner");
    else
        require(name == "resolved", "missing resolution");
    require(cat->scalar("SELECT COUNT(*) FROM tags") == "1000" &&
                cat->scalar("SELECT v FROM tags WHERE k='t999'") == "tag-999",
            "missing seed tag");
    bool both =
        cat->scalar(
            "SELECT COUNT(DISTINCT v) FROM tags WHERE k='t0' AND v IN ('home','renovation')") ==
        "2";
    ostringstream links;
    bool comma = false;
    for (int bucket = 1; bucket <= 2; bucket++) {
        auto p = load(file(dir, "input", bucket));
        Statement q(p->db, "SELECT v FROM links WHERE k=?");
        int count = 5 * width;
        for (char who : {'a', 'b'}) {
            int days = (who == side || stage >= 2) ? 91 : (stage == 1 ? 90 : 0);
            for (int d = 0; d <= 90; d++)
                require(q.get(token(bucket, d, who)) == (d < days ? "1" : ""), "wrong token");
            count += days;
        }
        if (bucket == 1) {
            const bool readded = side == 'b' || stage > 0;
            count += readded;
            require(q.get("i0:t0") == ((stage == 0 && side == 'b') ? "1" : "0"), "wrong removal");
            require(q.get("i0:t0:b") == (!readded ? "" : stage >= 4 ? "0" : "1"), "wrong re-add");
        }
        require(stoi(p->scalar("SELECT COUNT(*) FROM links")) == count, "wrong link count");
        require(q.get(link_key((bucket - 1) * width + 1, 0)) == "1", "missing seed link");
        require(Statement(p->db, "SELECT v FROM items WHERE k=?").get(item(bucket * width - 1)) ==
                    "file",
                "missing item");
        Statement active(p->db, "SELECT k FROM links WHERE v='1' ORDER BY k");
        while (active.step()) {
            auto key = reinterpret_cast<const char*>(sqlite3_column_text(active.stmt, 0));
            require(strspn(key, "0123456789:itab") == strlen(key), "unexpected synthetic key");
            if (comma)
                links << ',';
            links << '"' << key << "\":" << bucket;
            comma = true;
        }
    }
    cout << R"({"ok":true,"winner":")" << name << R"(","both_names":)" << boolalpha << both
         << R"(,"links":{)" << links.str() << "}}\n";
}

int main(int argc, char** argv) try {
    require(argc == 3 || argc == 5,
            "usage: ./durable prepare DIR | ./durable merge|verify DIR SIDE STAGE");
    string_view cmd = argv[1];
    fs::path dir(argv[2]);
    require(dir.is_absolute() && fs::is_directory(dir), "invalid directory");
    if (argc == 3) {
        require(cmd == "prepare", "expected prepare");
        prepare(dir);
    } else {
        string_view side = argv[3], stage = argv[4];
        require((side == "a" || side == "b") && stage.size() == 1 && stage[0] >= '0' &&
                    stage[0] <= '5',
                "invalid arguments");
        if (cmd == "merge")
            merge(dir, side[0], stage[0] - '0');
        else {
            require(cmd == "verify", "expected verify");
            verify(dir, side[0], stage[0] - '0');
        }
    }
} catch (const exception& e) {
    cerr << e.what() << '\n';
    return 1;
}
