# Your first project in Heddly

Suppose you saved a kitchen estimate as a file and bookmarked a supplier’s web page. You want to see them together, then narrow the list to the estimate you still need to check. You can do that with two tags, wherever the originals live.

## 1. Make a practice library

Use an [installed copy of Heddly](../integrations/desktop/README.md) and a Bash terminal. The commands below create a temporary library and a sample file. Keep this terminal open. Every command uses the practice library explicitly. You do not need Tailscale, Dashtext or an AI model.

```bash
demo=$(mktemp -d) && db="$demo/library.db" && heddly --db "$db" init
```

If that fails, stop and check the installation. Otherwise, add the file and a sample web address.

```bash
printf 'Cabinet estimate: 12 doors\n' > "$demo/estimate.txt"
estimate=$(heddly --db "$db" tag file "$demo/estimate.txt" home/kitchen/quotes active)
heddly --db "$db" tag url 'https://example.org/cabinets' home/kitchen review
```

The long value printed by `tag` is the item’s ID. We saved the file’s ID in `$estimate` for later. Tagging a URL saves the address without visiting it.

## 2. Find the estimate

Try these searches one at a time. Each line of output describes one result.

```bash
heddly --db "$db" find home/kitchen
heddly --db "$db" find home/kitchen active
heddly --db "$db" find --exact home/kitchen
```

| Search | Expected results | Why |
| --- | --- | --- |
| `home/kitchen` | File and web page | The slash makes `home/kitchen/quotes` a child of `home/kitchen`. |
| `home/kitchen active` | File only | Every requested tag must match. Only the file is active. |
| `--exact home/kitchen` | Web page only | The file has the child tag. Only the page has the parent tag itself. |

**Try it visually.** With the [Omarchy plugin](../integrations/omarchy/README.md) enabled, run the following command. **Super+Y opens your usual library**, so use this command each time you want the practice picker.

```bash
heddly --db "$db" summon browse
```

Type `estimate` to find the file. Press **Ctrl+K**, choose **Preview items tagged…** for `active`, and inspect the results. In a preview, **Enter** checks or unchecks an item. **Ctrl+Enter** opens every checked item, even those hidden by a filter. Press **Esc** to back out without opening anything. In ordinary search, **Enter** opens the highlighted item immediately.

Without the plugin, use `heddly --db "$db" browse` for terminal search. Follow the shortcuts shown there.

## 3. Add a tag and check your work

Open the practice picker again, find the estimate and press **Ctrl+Enter** to edit it. Type `review`, select the existing tag with **Enter**, then press **Ctrl+Enter** to save. To practice cancelling, press **Esc** instead and follow the discard prompt, then retry.

In a terminal, the equivalent one-step change is

```bash
heddly --db "$db" tag file "$demo/estimate.txt" review
```

Check that both items now need review. Then finish reviewing the estimate and remove that one assignment.

```bash
heddly --db "$db" find review
heddly --db "$db" untag "$estimate" review
heddly --db "$db" find review
```

Only the web page should remain in the last search. The file still has `active` and `home/kitchen/quotes`. If you want to try [agent-assisted review](agent-workflow.md#try-the-practice-project), this is a good stopping point.

## 4. Recover a moved file

Move the practice file and search again.

```bash
mv "$demo/estimate.txt" "$demo/revised estimate.txt"
heddly --db "$db" find active
```

The result still has its tags, but its status is `unavailable`. Repair the original item so it keeps its ID and history.

```bash
heddly --db "$db" repair "$estimate" "$demo/revised estimate.txt"
```

Check both paths. Type `repair` and press **Enter** to confirm, or press **Enter** alone to cancel. Run `heddly --db "$db" find active` again. After confirmation the path should end in `revised estimate.txt` and the status should be `present`.

In the graphical picker, press **Enter** on a missing or changed file, paste its absolute path and press **Enter** to review. **Cancel** is selected first. Press **Tab**, then **Enter** to confirm. If another item already owns the destination, Heddly keeps both items separate. [Read about repair and sync](sync.md#repair-a-file).

## 5. Finish and use your own library

Close the practice picker. The command below prints the temporary directory so you can inspect it and remove that one folder in your file manager. If you created other files there, keep them.

```bash
printf 'Practice folder: %s\n' "$demo"
unset demo db estimate
```

For your own library, follow [desktop setup](../integrations/desktop/README.md). Initialize it once with `heddly init` if needed. Check [what sync shares](sync.md) before adding private URLs or paths. On Omarchy, use **Open With → Edit Tags in Heddly** on a file, then **Super+Y** to find it. Try **Ctrl+B** on several results and **Ctrl+K → Basket** to add a shared tag to the whole group.

[All picker shortcuts](../integrations/omarchy/README.md#interaction) · [Optional related tags](semantic-suggestions.md) · [Back to Heddly](../README.md)
