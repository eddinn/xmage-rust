import com.google.gson.Gson;
import java.io.*;
import java.util.*;
import java.util.stream.Collectors;
import mage.cards.*;
import mage.cards.decks.*;
import mage.cards.repository.*;
import mage.constants.SetType;
import mage.deck.*;
import mage.filter.FilterMana;

/** Offline release tool. Use the client jars, including the stock deck editor's validators.
 * From a scratch copy of mage-client run
 * java -cp 'lib/*:plugins/*' /path/to/DumpXmageCards.java cards.jsonl
 */
class DumpXmageCards {
    static final Map<String, Integer> penny = PennyDreadfulLegalityUtil.getLegalCardList();

    // Constructed.legalSets and legalRarity each consider every printing of the name.
    record Format(String key, Collection<?> sets, Collection<?> singles, Collection<?> rarities,
                  Collection<?> banned, Collection<?> restricted) {
        static Collection<?> field(Constructed c, String key) throws Exception {
            var f = Constructed.class.getDeclaredField(key);
            f.setAccessible(true);
            return (Collection<?>) f.get(c);
        }
        Format(String key, Constructed c) throws Exception {
            this(key, c.getSetCodes(), field(c,"singleCards"), field(c,"rarities"),
                field(c,"banned"), field(c,"restricted"));
        }
        String status(String name, List<CardInfo> cards) {
            if (key.equals("penny") ? !penny.containsKey(name) : banned.contains(name)) return "banned";
            if (!sets.isEmpty() && !singles.contains(name)
                    && cards.stream().noneMatch(c -> sets.contains(c.getSetCode()))) return null;
            if (!rarities.isEmpty() && cards.stream().noneMatch(c -> rarities.contains(c.getRarity()))) return null;
            return restricted.contains(name) ? "restricted" : "legal";
        }
    }

    static String words(Collection<?> items) {
        return items.stream().map(Object::toString).collect(Collectors.joining(" "));
    }
    static String identity(FilterMana m) {
        return (m.isWhite()?"W":"") + (m.isBlue()?"U":"") + (m.isBlack()?"B":"")
             + (m.isRed()?"R":"") + (m.isGreen()?"G":"");
    }
    static Map<String,Object> printing(CardInfo i) {
        Map<String,Object> p = new TreeMap<>();
        var set = Sets.findSet(i.getSetCode());
        p.put("set", i.getSetCode().toLowerCase(Locale.ROOT));
        p.put("custom", set.getSetType() == SetType.CUSTOM_SET);
        p.put("set_name", set.getName());
        p.put("collector_number", i.getCardNumber());
        p.put("rarity", i.getRarity().name().toLowerCase(Locale.ROOT));
        p.put("cmc", i.getManaValue());
        p.put("mana_cost", String.join("", i.getManaCosts(CardInfo.ManaCostSide.ALL)));
        p.put("colors", i.getColor().getColors().stream().map(Object::toString).toList());
        String type = (words(i.getSupertypes()) + " " + words(i.getTypes())).trim();
        if (!i.getSubTypes().isEmpty()) type += " — " + words(i.getSubTypes());
        p.put("type_line", type);
        if (!i.getPower().isEmpty()) p.put("power", i.getPower());
        if (!i.getToughness().isEmpty()) p.put("toughness", i.getToughness());
        if (!i.getStartingLoyalty().isEmpty()) p.put("loyalty", i.getStartingLoyalty());
        return p;
    }
    public static void main(String[] args) throws Exception {
        CardScanner.scan();
        var formats = List.of(new Format("standard",new Standard()), new Format("pioneer",new Pioneer()),
            new Format("modern",new Modern()), new Format("legacy",new Legacy()),
            new Format("vintage",new Vintage()), new Format("pauper",new Pauper()),
            new Format("historic",new Historic()), new Format("commander",new Commander()),
            new Format("oathbreaker",new Oathbreaker()), new Format("standardbrawl",new Brawl()),
            new Format("penny",new PennyDreadfulCommander()));
        var all = CardRepository.instance.findCards(new CardCriteria()).stream()
            .collect(Collectors.groupingBy(CardInfo::getName, TreeMap::new, Collectors.toList()));
        var gson = new Gson();
        try (var out = new BufferedWriter(new FileWriter(args[0]))) {
            for (var entry : all.entrySet()) {
                var name = entry.getKey();
                var cards = entry.getValue();
                cards.sort(Comparator.comparing(CardInfo::getSetCode).thenComparing(CardInfo::getCardNumber));
                var card = cards.get(0).createCard();
                var legal = new TreeMap<String,String>();
                for (var f : formats) legal.put(f.key(), f.status(name, cards));
                boolean x = card.getManaCostSymbols().stream().anyMatch(s -> s.contains("X"))
                    || card.getAbilities().stream().anyMatch(a -> a.getManaCostSymbols().stream().anyMatch(s -> s.contains("X")));
                out.write(gson.toJson(Map.of("name", name, "rules", card.getRules(), "x", x,
                    "identity", identity(card.getColorIdentity()), "legal", legal,
                    "cards", cards.stream().map(DumpXmageCards::printing).toList())));
                out.newLine();
            }
        }
    }
}
