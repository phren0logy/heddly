#include "peer.hpp"

int main(int argc, char** argv) try {
    require(argc==2,"usage: run N");
    int n=stoi(argv[1]);
    require(n>=90 && n<=100000,"N outside benchmark range");
    Peer a;
    auto t=Clock::now();
    a.seed(n);
    double seed=elapsed(t);
    t=Clock::now();
    a.lookup(n);
    double lookup=elapsed(t);
    Snapshot image;
    t=Clock::now();
    image.data=sqlite3_serialize(a.db,"main",&image.size,0);
    require(image.data,"serialize failed");
    double snapshot=elapsed(t);
    int rss_kib=rss();

    // Restart reads the image but must never emit writes as A.
    t=Clock::now();
    Peer source(&image);
    source.verify_initial();
    require(source.site()==a.site(),"restart changed site");
    double restart=elapsed(t);
    t=Clock::now();
    auto b=make_unique<Peer>();
    b->bootstrap(source);
    double load=elapsed(t)+restart;
    int va=a.version(), vb=b->version();
    t=Clock::now();
    a.edit('a');
    b->edit('b');
    double edit=elapsed(t);
    t=Clock::now();
    string da=a.delta(va,92),db=b->delta(vb,93);
    double export_ms=elapsed(t);
    t=Clock::now();
    a.apply(db);
    b->apply(da);
    string winner=a.label();
    require((winner=="home" || winner=="renovation") && b->label()==winner,"divergent labels");
    double merge=elapsed(t);
    a.verify(n,winner);
    b->verify(n,winner);
    t=Clock::now();
    a.apply(db);
    b->apply(da);
    require(a.label()==winner && b->label()==winner,"replay changed winner");
    double duplicate=elapsed(t);
    a.verify(n,winner);
    b->verify(n,winner);
    auto c=make_unique<Peer>();
    c->bootstrap(source);
    require(b->site()!=c->site(),"B and C share ID");

    c->apply(db);
    c->apply(da);
    c->verify(n,winner);
    c->apply(db);
    c->verify(n,winner);
    t=Clock::now();
    Peer recovery_source(&image);
    Peer recovered;
    recovered.bootstrap(recovery_source);
    recovered.apply(da);
    require(recovered.label()=="home","rebuild winner");
    double rebuild=elapsed(t);
    recovered.verify(n,"home",true);
    int vc=c->version();
    c->exec("UPDATE tags SET v='trusted-C' WHERE k='t999'");
    recovered.apply(c->delta(vc,1));
    bool dep=recovered.scalar("SELECT v FROM tags WHERE k='t999'")=="trusted-C" &&
        Statement(recovered.db,"SELECT v FROM links WHERE k=?").get("i0:t0:b").empty();

    // The current queryable value, without replaying historical operations.
    bool both_names = a.scalar("SELECT count(DISTINCT v) FROM tags WHERE k='t0' AND v IN ('home','renovation')")=="2";
    string warm_ms, warm_bytes;
    for (int j=0;j<21;j++) {
        int last=a.version();
        string value="warm-"+to_string(j);
        t=Clock::now();
        Statement(a.db,"UPDATE tags SET v=?2 WHERE k=?1").put("t998",value);
        string update=a.delta(last,1);
        b->apply(update);
        require(b->scalar("SELECT v FROM tags WHERE k='t998'")==value,"warm update failed");
        double ms=elapsed(t);
        if (j) { warm_ms += ","; warm_bytes += ","; }
        warm_ms += to_string(ms);
        warm_bytes += to_string(update.size());
    }

    cout << "{\"seed_ms\":" << seed << ",\"lookup_ms\":" << lookup
         << ",\"snapshot_ms\":" << snapshot << ",\"snapshot_bytes\":" << image.size
         << ",\"load_ms\":" << load << ",\"restart_ms\":" << restart << ",\"rss_kib\":" << rss_kib
         << ",\"edit_ms\":" << edit << ",\"export_ms\":" << export_ms
         << ",\"delta_bytes\":" << da.size()+db.size() << ",\"merge_ms\":" << merge
         << ",\"duplicate_ms\":" << duplicate << ",\"rebuild_ms\":" << rebuild
         << ",\"winner\":\"" << winner << "\",\"both_names\":" << boolalpha << both_names << ",\"converged\":true,"
            "\"replay_ok\":true,\"excluded_ok\":true,\"dependent_visible\":" << boolalpha << dep
         << ",\"warm_ms\":[" << warm_ms << "],\"warm_bytes\":[" << warm_bytes << "]}\n";
} catch(const exception& e) {
    cerr << e.what() << '\n';
    return 1;
}
