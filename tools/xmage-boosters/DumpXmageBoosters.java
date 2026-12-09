import java.io.FileWriter;
import java.io.PrintWriter;
import java.util.ArrayList;
import java.util.List;
import mage.cards.Card;
import mage.cards.ExpansionSet;
import mage.cards.Sets;
import mage.cards.repository.CardScanner;

/**
 * Opens boosters of every XMage set that has them with XMage's own ExpansionSet.createBooster
 * (the stock card selector's Open Booster), and writes each booster as its cards' set codes
 * and collector numbers, for the Rust client's Open Booster.
 *
 * Run in an empty folder (XMage builds its card database there) or one holding a copy of the
 * server's db/cards.h2.mv.db, then pack the output with pack.py:
 * javac -cp 'lib/*:plugins/*' DumpXmageBoosters.java
 * java -cp '.:lib/*:plugins/*' DumpXmageBoosters 150 xmage-boosters-raw.tsv
 */
public class DumpXmageBoosters {
    public static void main(String[] args) throws Exception {
        int count = Integer.parseInt(args[0]);
        CardScanner.scan();
        try (PrintWriter out = new PrintWriter(new FileWriter(args[1]))) {
            for (ExpansionSet set : Sets.getInstance().values()) {
                if (!set.hasBoosters()) {
                    continue;
                }
                for (int i = 0; i < count; i++) {
                    List<String> cards = new ArrayList<>();
                    for (Card card : set.createBooster()) {
                        cards.add(card.getExpansionSetCode() + ":" + card.getCardNumber());
                    }
                    out.println(set.getCode() + "\t" + String.join(" ", cards));
                }
            }
        }
    }
}
