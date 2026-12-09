import java.io.FileWriter;
import java.io.PrintWriter;
import java.util.Collections;
import java.util.HashSet;
import java.util.Set;
import mage.cards.RateCard;
import mage.cards.repository.CardCriteria;
import mage.cards.repository.CardInfo;
import mage.cards.repository.CardRepository;
import mage.cards.repository.CardScanner;
import mage.view.CardView;

/**
 * Writes the "draft rating" the stock card viewer shows under each card (MageBook.addCard:
 * RateCard.rateCard of the card's CardView, made as MageBook makes it from the repository's
 * mock card) for every card of every XMage set: set code, card name and rating. Stock keys
 * the rating by set and name, so each pair is written once.
 *
 * Run in an empty folder (XMage builds its card database there), then pack with pack.py:
 * javac -cp 'lib/*:plugins/*' DumpXmageRatings.java
 * java -cp '.:lib/*:plugins/*' DumpXmageRatings xmage-ratings-raw.tsv
 */
public class DumpXmageRatings {
    public static void main(String[] args) throws Exception {
        CardScanner.scan();
        Set<String> written = new HashSet<>();
        try (PrintWriter out = new PrintWriter(new FileWriter(args[0]))) {
            for (CardInfo info : CardRepository.instance.findCards(new CardCriteria())) {
                String key = info.getSetCode() + "\t" + info.getName();
                if (!written.add(key)) {
                    continue;
                }
                CardView view = new CardView(info.createMockCard());
                out.println(key + "\t" + RateCard.rateCard(view, Collections.emptyList()));
            }
        }
        System.exit(0);
    }
}
