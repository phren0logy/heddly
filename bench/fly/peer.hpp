#pragma once
// Synthetic in-memory SQLite benchmark, never run against user data.
#include <sqlite3.h>
#include <chrono>
#include <cstring>
#include <fstream>
#include <iostream>
#include <memory>
#include <stdexcept>
#include <string>

using namespace std;
using Clock = chrono::steady_clock;

static void require(bool ok, string_view error) {
    if (!ok) throw runtime_error(string(error));
}
static double elapsed(Clock::time_point start) {
    return chrono::duration<double,milli>(Clock::now()-start).count();
}
static int rss(string_view field="VmRSS:") {
    ifstream status("/proc/self/status");
    string line;
    while (getline(status, line))
        if (line.starts_with(field)) return stoi(line.substr(field.size()));
    throw runtime_error("missing memory measurement");
}

struct Snapshot {
    sqlite3_int64 size = 0;
    unsigned char *data = nullptr;
    ~Snapshot() { sqlite3_free(data); }
};

static void check(sqlite3* db, int rc) {
    if (rc != SQLITE_OK) throw runtime_error(sqlite3_errmsg(db));
}

struct Statement {
    sqlite3* db;
    sqlite3_stmt* stmt = nullptr;
    Statement(sqlite3* db, const char* sql) : db(db) {
        check(db, sqlite3_prepare_v2(db, sql, -1, &stmt, nullptr));
    }
    ~Statement() { sqlite3_finalize(stmt); }
    bool step() {
        int rc = sqlite3_step(stmt);
        if (rc == SQLITE_ROW) return true;
        if (rc != SQLITE_DONE) throw runtime_error(sqlite3_errmsg(db));
        return false;
    }
    void text(int col, string_view s) {
        check(db, sqlite3_bind_text(stmt,col,s.data(),s.size(),SQLITE_TRANSIENT));
    }
    void finish() {
        require(!step(),"unexpected row");
        check(db, sqlite3_reset(stmt));
    }
    void put(string_view k, string_view v) {
        text(1,k);
        text(2,v);
        finish();
    }
    string get(string_view k) {
        text(1,k);
        string v;
        if (step()) v = reinterpret_cast<const char*>(sqlite3_column_text(stmt,0));
        check(db, sqlite3_reset(stmt));
        return v;
    }
};

// Fixed schema as returned by Fly for these three text-valued tables.
// The benchmark round-trips every field. This is not a general wire protocol.
constexpr char types[] = "tbttiibiit";
constexpr char insert_change[] = "INSERT INTO crsql_changes VALUES (?,?,?,?,?,?,?,?,?,?)";

static void encode(string& data, uint64_t n) {
    while (n>=128) {
        data.push_back(static_cast<char>((n & 127) | 128));
        n >>= 7;
    }
    data.push_back(static_cast<char>(n));
}
static uint64_t decode(string_view& data) {
    uint64_t n=0;
    for (int shift=0; shift < 64 && !data.empty(); shift+=7) {
        unsigned char b = data[0];
        data.remove_prefix(1);
        n |= uint64_t(b&127) << shift;
        if (b<128) return n;
    }
    throw runtime_error("truncated delta");
}
static string item(int i) { return "i"+to_string(i); }
static string tag(int t) { return "t"+to_string(t); }
static string link_key(int i, int s) { return item(i)+":"+tag((7*i+s)%1000); }
static string daily(int i, char peer) { return item(i)+":"+tag(900+i)+":"+peer; }

struct Peer {
    sqlite3* db = nullptr;
    void exec(const char* sql) {
        check(db,sqlite3_exec(db,sql,nullptr,nullptr,nullptr));
    }
    string scalar(const char* sql) {
        Statement q(db,sql);
        require(q.step(),"missing scalar");
        return reinterpret_cast<const char*>(sqlite3_column_text(q.stmt,0));
    }
    explicit Peer(const Snapshot* image=nullptr) {
        check(db, sqlite3_open(":memory:",&db));
        if (image) {
            // Copy for an independent, writable restart with the same site ID.
            auto bytes = static_cast<unsigned char*>(sqlite3_malloc64(image->size));
            require(bytes,"snapshot allocation failed");
            memcpy(bytes,image->data,image->size);
            check(db,sqlite3_deserialize(db,"main",bytes,image->size,image->size,
                   SQLITE_DESERIALIZE_FREEONCLOSE|SQLITE_DESERIALIZE_RESIZEABLE));
        }
        check(db,sqlite3_db_config(db,SQLITE_DBCONFIG_ENABLE_LOAD_EXTENSION,1,nullptr));
        char* err = nullptr;
        if (sqlite3_load_extension(db,"./build/crsqlite.so",nullptr,&err) != SQLITE_OK)
            throw runtime_error(err ? err : "loading extension failed");
        check(db,sqlite3_db_config(db,SQLITE_DBCONFIG_ENABLE_LOAD_EXTENSION,0,nullptr));
        require(scalar("SELECT crsql_version()")=="170000","wrong fork version");
        if (!image) {
            exec("CREATE TABLE items(k TEXT NOT NULL PRIMARY KEY,v TEXT);"
                 "CREATE TABLE tags(k TEXT NOT NULL PRIMARY KEY,v TEXT);"
                 "CREATE TABLE links(k TEXT NOT NULL PRIMARY KEY,v TEXT);"
                 "SELECT crsql_as_crr('items');"
                 "SELECT crsql_as_crr('tags');"
                 "SELECT crsql_as_crr('links');");
        }
    }
    ~Peer() {
        sqlite3_exec(db,"SELECT crsql_finalize()",nullptr,nullptr,nullptr);
        sqlite3_close(db);
    }
    void seed(int n, int first=0, bool include_tags=true) {
        Statement it(db,"INSERT INTO items VALUES(?,?)");
        Statement ts(db,"INSERT INTO tags VALUES(?,?)");
        Statement ls(db,"INSERT INTO links VALUES(?,?)");
        exec("BEGIN");
        if (include_tags)
            for (int t=0;t<1000;t++) ts.put(tag(t),"tag-"+to_string(t));
        for (int i=first;i<n;i++) {
            it.put(item(i),"file");
            for(int s=0;s<5;s++) ls.put(link_key(i,s),"1");
        }
        exec("COMMIT");
    }
    void lookup(int n) {
        Statement q(db,"SELECT v FROM links WHERE k=?");
        for(int j=0;j<10000;j++)
            require(q.get(link_key((j*7919)%n,0))=="1","lookup failed");
    }
    string site() { return scalar("SELECT hex(crsql_site_id())"); }
    int version() { return stoi(scalar("SELECT crsql_db_version()")); }
    string label() { return scalar("SELECT v FROM tags WHERE k='t0'"); }
    void verify_initial() {
        require(label()=="tag-0" &&
            scalar("SELECT v FROM links WHERE k='i0:t0'")=="1","missing seed");
    }
    void bootstrap(Peer& source, bool full_library=true) {
        require(site()!=source.site(),"duplicate writer ID");
        Statement rows(source.db,"SELECT * FROM crsql_changes");
        Statement add(db,insert_change);
        exec("BEGIN");
        while(rows.step()) {
            for (int j=0;j<10;j++)
                check(db,sqlite3_bind_value(add.stmt,j+1,sqlite3_column_value(rows.stmt,j)));
            add.finish();
        }
        exec("COMMIT");
        if (full_library) verify_initial();
    }
    void edit(char peer) {
        Statement insert(db,"INSERT INTO links VALUES(?,?)");
        exec("BEGIN");
        exec(peer=='a' ? "UPDATE tags SET v='home' WHERE k='t0'" :
                         "UPDATE tags SET v='renovation' WHERE k='t0'");
        exec("UPDATE links SET v='0' WHERE k='i0:t0'");
        if (peer=='b') insert.put("i0:t0:b","1");
        for (int d=0;d<90;d++) insert.put(daily(d,peer),"1");
        exec("COMMIT");
    }
    string delta(int frontier, int expected) {
        Statement query(db,"SELECT * FROM crsql_changes WHERE site_id=crsql_site_id() AND db_version>?");
        check(db,sqlite3_bind_int(query.stmt,1,frontier));
        string bytes;
        int count=0;
        while (query.step()) {
            count++;
            for (int j=0;j<10;j++) {
                auto s=query.stmt;
                int type=sqlite3_column_type(s,j);
                if (types[j]=='i') {
                    require(type==SQLITE_INTEGER,"expected integer");
                    encode(bytes,sqlite3_column_int64(s,j));
                } else {
                    require(type==(types[j]=='t'?SQLITE_TEXT:SQLITE_BLOB),"unexpected delta type");
                    const auto *v=static_cast<const char*>(sqlite3_column_blob(s,j));
                    int len=sqlite3_column_bytes(s,j);
                    encode(bytes,len);
                    bytes.append(v,len);
                }
            }
        }
        require(count==expected,"wrong delta change count");
        return bytes;
    }
    void apply(string_view bytes) {
        Statement add(db,insert_change);
        exec("BEGIN");
        while (!bytes.empty()) {
            for (int j=0;j<10;j++) {
                uint64_t x=decode(bytes);
                if (types[j]=='i') {
                    check(db,sqlite3_bind_int64(add.stmt,j+1,x));
                } else {
                    require(x<=bytes.size(),"truncated field");
                    if (types[j]=='b')
                        check(db,sqlite3_bind_blob(add.stmt,j+1,bytes.data(),x,SQLITE_TRANSIENT));
                    else add.text(j+1,bytes.substr(0,x));
                    bytes.remove_prefix(x);
                }
            }
            add.finish();
        }
        exec("COMMIT");
    }
    void verify(int n, const string& winner, bool exclude=false) {
        require(label()==winner,"wrong winner");
        Statement q(db,"SELECT v FROM links WHERE k=?");
        require(q.get("i0:t0")=="0" && q.get("i0:t0:b")==(exclude?"":"1"),"wrong membership");
        for (int d=0;d<90;d++)
            require(q.get(daily(d,'a'))=="1" && q.get(daily(d,'b'))==(exclude?"":"1"),"missing day");
        require(q.get("i1:t7")=="1" && Statement(db,"SELECT v FROM items WHERE k=?").get(item(n-1))=="file"
            && Statement(db,"SELECT v FROM tags WHERE k=?").get("t999")=="tag-999","lost seed");
        require(stoi(scalar("SELECT COUNT(*) FROM links"))==5*n+(exclude?90:181),"wrong link count");
    }
};
