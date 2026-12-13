// Fresh synthetic images only. Peers never write back to their base files.
#include "peer.hpp"
#include <filesystem>

struct Layout {
    int n, shards;
    string dir;
    int width() const { return n / shards; }
    int catalogue() const { return shards == 1 ? 0 : -1; }
    int start(int bucket) const { return bucket < 0 ? 0 : bucket * width(); }
    int end(int bucket) const { return bucket+1 == shards ? n : (bucket+1)*width(); }
    string path(char side, int bucket) const {
        return dir + "/" + side + to_string(bucket) + ".db";
    }
};

static sqlite3_int64 save(Peer& peer, const string& path) {
    Snapshot image;
    image.data = sqlite3_serialize(peer.db,"main",&image.size,0);
    require(image.data,"serialize failed");
    ofstream file(path,ios::binary);
    file.write(reinterpret_cast<char*>(image.data),image.size);
    file.close();
    require(file.good(),"write failed");
    return image.size;
}

static unique_ptr<Peer> load(const string& path) {
    ifstream file(path,ios::binary|ios::ate);
    Snapshot image;
    image.size = file.tellg();
    require(image.size>0,"missing snapshot");
    image.data = static_cast<unsigned char*>(sqlite3_malloc64(image.size));
    require(image.data,"out of memory");
    file.seekg(0);
    file.read(reinterpret_cast<char*>(image.data),image.size);
    require(file.good(),"read failed");
    return make_unique<Peer>(&image);
}

static void seed(const Layout& layout) {
    sqlite3_int64 bytes=0;
    double primary=0, provision=0;
    for (int i=layout.catalogue(); i<layout.shards; i++) {
        auto t = Clock::now();
        Peer a;
        a.seed(layout.end(i),layout.start(i),i==layout.catalogue());
        bytes += save(a,layout.path('a',i));
        primary += elapsed(t);
        t = Clock::now();
        Peer b;
        b.bootstrap(a,false);
        save(b,layout.path('b',i));
        provision += elapsed(t);
    }
    cout << "{\"seed_ms\":" << primary << ",\"snapshot_bytes\":" << bytes
         << ",\"provision_ms\":" << provision << "}\n";
}

struct Changes {
    bool labels;
    int bucket, first, k;
    string key(int day, char side) const {
        return item(first+day/k)+":"+tag(900+day)+":"+side;
    }
    int apply_local(Peer& peer, char side) const {
        int expected=0;
        peer.exec("BEGIN");
        if (labels) {
            peer.exec(side=='a' ? "UPDATE tags SET v='home' WHERE k='t0'" :
                                  "UPDATE tags SET v='renovation' WHERE k='t0'");
            expected++;
        }
        if (bucket>=0) {
            Statement insert(peer.db,"INSERT INTO links VALUES(?,?)");
            if (bucket==0) {
                peer.exec("UPDATE links SET v='0' WHERE k='i0:t0'");
                expected++;
                if (side=='b') {
                    insert.put("i0:t0:b","1");
                    expected++;
                }
            }
            for (int d=bucket;d<90;d+=k) {
                insert.put(key(d,side),"1");
                expected++;
            }
        }
        peer.exec("COMMIT");
        return expected;
    }
    string read(Peer& peer, char other) const {
        if (labels) return peer.label();
        return Statement(peer.db,"SELECT v FROM links WHERE k=?").get(key(bucket,other));
    }
    void verify(Peer& peer, const string& winner) const {
        if (labels) require(peer.label()==winner,"divergent name");
        if (bucket<0) return;
        Statement q(peer.db,"SELECT v FROM links WHERE k=?");
        if (bucket==0) require(q.get("i0:t0")=="0" && q.get("i0:t0:b")=="1","wrong membership");
        for (int d=bucket;d<90;d+=k)
            require(q.get(key(d,'a'))=="1" && q.get(key(d,'b'))=="1","missing day");
    }
};

static void probe(const Layout& layout, int k) {
    double open=0, loading=0, edit=0, exchange=0;
    int memory=0, written=0;
    string warm, winner;
    size_t bytes=0;
    bool both_names=false;
    {
        auto t=Clock::now();
        auto a=load(layout.path('a',layout.catalogue()));
        auto separate=layout.shards==1 ? nullptr : load(layout.path('a',0));
        Peer& items=separate ? *separate : *a;
        require(a->label()=="tag-0" &&
                items.scalar("SELECT v FROM links WHERE k='i0:t0'")=="1" &&
                items.scalar("SELECT v FROM items WHERE k='i0'")=="file","missing initial state");
        open=elapsed(t);
        memory=rss();
        auto b=load(layout.path('b',layout.catalogue()));
        require(a->site()!=b->site(),"writer identity conflict");
        for (int j=0;j<21;j++) {
            int last=a->version();
            string value="warm-"+to_string(j);
            t=Clock::now();
            Statement(a->db,"UPDATE tags SET v=?2 WHERE k=?1").put("t998",value);
            b->apply(a->delta(last,1));
            require(b->scalar("SELECT v FROM tags WHERE k='t998'")==value,"rename failed");
            double ms=elapsed(t);
            if(j) warm+=",";
            warm+=to_string(ms);
        }
    }
    auto start=Clock::now();
    for (int i=layout.catalogue();i<k;i++) {
        Changes changes{i==layout.catalogue(),i,layout.start(i),k};
        auto t=Clock::now();
        auto a=load(layout.path('a',i));
        auto b=load(layout.path('b',i));
        loading+=elapsed(t);
        require(a->site()!=b->site(),"writer identity conflict");
        int va=a->version(), vb=b->version();
        t=Clock::now();
        int na=changes.apply_local(*a,'a'), nb=changes.apply_local(*b,'b');
        edit+=elapsed(t);
        written+=na+nb;
        t=Clock::now();
        string da=a->delta(va,na), db=b->delta(vb,nb);
        a->apply(db);
        b->apply(da);
        string left=changes.read(*a,'b'), right=changes.read(*b,'a');
        exchange+=elapsed(t);
        require(left==right,"readback mismatch");
        if(changes.labels) {
            winner=left;
            require(winner=="home" || winner=="renovation","wrong winner");
            both_names=a->scalar("SELECT count(DISTINCT v) FROM tags WHERE k='t0' AND v IN ('home','renovation')")=="2";
        } else require(left=="1","missing token");
        bytes+=da.size()+db.size();
        changes.verify(*a,winner);
        changes.verify(*b,winner);
        a->apply(db);
        b->apply(da);
        changes.verify(*a,winner);
        changes.verify(*b,winner);
    }
    double sync=elapsed(start);
    require(written==185 && bytes>0,"invalid edit count");
    cout << "{\"open_ms\":" << open << ",\"rss_kib\":" << memory << ",\"warm_ms\":[" << warm
         << "],\"sync_ms\":" << sync << ",\"load_ms\":" << loading << ",\"edit_ms\":" << edit
         << ",\"exchange_ms\":" << exchange << ",\"delta_bytes\":" << bytes
         << ",\"peak_kib\":" << rss("VmHWM:") << ",\"images\":" << k-layout.catalogue() << ",\"winner\":\"" << winner
         << "\",\"converged\":true,\"replay_ok\":true,\"both_names\":" << boolalpha << both_names << "}\n";
}

int main(int argc, char** argv) try {
    require(argc==5 || argc==6,"usage: ./partition seed N S DIR | ./partition probe N S DIR K");
    Layout layout{stoi(argv[2]),stoi(argv[3]),argv[4]};
    require(layout.shards>0 && layout.shards<=64 && layout.width()>=90,"invalid layout");
    require(filesystem::path(layout.dir).is_absolute() && filesystem::is_directory(layout.dir),"invalid directory");
    if (argc==5 && string_view(argv[1])=="seed") seed(layout);
    else {
        require(argc==6 && string_view(argv[1])=="probe","invalid arguments");
        int k=stoi(argv[5]);
        require(k>0 && k<=layout.shards,"invalid bucket count");
        probe(layout,k);
    }
} catch(const exception& e) {
    cerr << e.what() << '\n';
    return 1;
}
