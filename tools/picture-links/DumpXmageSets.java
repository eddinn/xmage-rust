import java.io.FileWriter;
import java.io.PrintWriter;
import java.text.SimpleDateFormat;
import java.util.Calendar;
import java.util.Date;
import java.util.GregorianCalendar;
import java.util.List;
import java.util.Set;
import java.util.stream.Collectors;
import mage.cards.ExpansionSet;
import mage.cards.Sets;
import mage.deck.Standard;

/**
 * Writes XMage's sets as the stock client's Download images dialog sees them, for
 * extract.py: code, name, release date, set type, and whether the set is in the dialog's
 * MODERN and STANDARD lists (ConstructedFormats: Modern = a Modern-legal set type released
 * after 2003-07-27; Standard = the Standard validator's set codes today), whether the set
 * has boosters (ExpansionSet.hasBoosters, which the stock random draft pool lists), its
 * block (ExpansionSet.getBlockName, empty for none), which the card selector's "* X Block"
 * entries group by, and the stock card viewer's "N cards of M are available" (MageBook's
 * set statistics): the card numbers the set has, and the numbers missing between its
 * lowest and highest.
 *
 * javac -cp 'server/lib/*' DumpXmageSets.java
 * java -cp 'server/lib/*:.' DumpXmageSets xmage-sets-raw.tsv
 */
public class DumpXmageSets {
    public static void main(String[] args) throws Exception {
        Date modernDate = new GregorianCalendar(2003, Calendar.JULY, 28 - 1).getTime();
        List<String> standard = new Standard().getSetCodes();
        SimpleDateFormat day = new SimpleDateFormat("yyyy-MM-dd");
        try (PrintWriter out = new PrintWriter(new FileWriter(args[0]))) {
            for (ExpansionSet set : Sets.getInstance().values()) {
                boolean modern = set.getSetType().isModernLegal() && set.getReleaseDate().after(modernDate);
                // As MageBook.updateCardsInfo counts them.
                Set<Integer> have = set.getSetCardInfo().stream()
                        .map(ExpansionSet.SetCardInfo::getCardNumberAsInt)
                        .collect(Collectors.toSet());
                int start = have.stream().min(Integer::compareTo).orElse(9999);
                int end = have.stream().max(Integer::compareTo).orElse(0);
                long missing = java.util.stream.IntStream.range(start, end + 1)
                        .filter(number -> !have.contains(number)).count();
                out.println(String.join("\t", set.getCode(), set.getName(), day.format(set.getReleaseDate()),
                        set.getSetType().name(), modern ? "1" : "0", standard.contains(set.getCode()) ? "1" : "0",
                        set.hasBoosters() ? "1" : "0", set.getBlockName() == null ? "" : set.getBlockName(),
                        String.valueOf(have.size()), String.valueOf(missing)));
            }
        }
    }
}
