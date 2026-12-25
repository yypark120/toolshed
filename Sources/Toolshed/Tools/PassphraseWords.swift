/// Short, common words for passphrases. Each one picked adds about 11.2 bits.
enum PassphraseWords {
    static let all = """
    able acid acorn actor adapt adult affair afford afraid agent agree ahead alarm album alert alien alike alive
    alley allow almond alone alpha also amber amount ample angle angry animal ankle annual answer anthem antique
    anvil apart apple apron arbor arcade arch arena argue arise armor army aroma arrive arrow artist ash aside
    aspect asset atlas atom attic audio audit august aunt author autumn avenue award aware awning axis baby bacon
    badge bagel baker balance balcony ball bamboo banana band banjo bank banner barber bargain bark barley barn
    barrel base basil basin basket batch bath baton battery bay beach beacon bead beak beam bean bear beard beast
    beat beaver become bedroom beef beetle begin behave behind being bell belong below belt bench bend berry best
    better beyond bicycle bike bill binder birch bird birth biscuit bishop bitter black blade blame blank blanket
    blast blaze blend bless blind blink bliss block blond bloom blossom blouse blue bluff blunt blush board boast
    boat body boil bold bolt bond bone bonus book boost boot border borrow boss both bottle bottom bounce bound
    bowl boxer bracket braid brain brake branch brand brass brave bread break breeze brick bride bridge brief
    bright brim bring brisk broad broccoli broken bronze brook broom brother brown brush bubble bucket buckle
    budget buffalo buffet bugle build bulb bulk bull bumper bundle bunny burger burrow burst bush busy butter
    button buyer buzz cabin cable cactus cadet cafe cage cake calf calm camel camera camp canal canary candle
    candy cane canoe canopy canvas canyon capable cape capital captain caramel carbon card cargo carpet carrot
    carry cart carve cascade case cash casino cast castle casual catalog catch cater cattle cause caution cave
    cedar ceiling celery cellar cello cement census center cereal chain chair chalk champion chance change channel
    chant chaos chapel chapter charge chariot charm chart chase chat cheap check cheek cheer cheese chef cherry
    chess chest chew chicken chief child chill chime chimney chin chip chisel choice choir choose chord chorus
    chrome chunk cider cigar cinder cinema circle circus citizen city civil claim clam clamp clap clash clasp
    class clause claw clay clean clear clerk clever click client cliff climate climb clinic clip cloak clock clone
    close cloth cloud clover clown club clue clump clumsy cluster coach coal coast coat cobalt cobra cocoa coconut
    code coffee coil coin cola cold collar college colony color colt column comb come comedy comet comfort comic
    comma common compass concert conduct cone confirm coral cord core cork corn corner correct cost cottage cotton
    couch cougar count country county couple courage course court cousin cover cow cozy crab crack cradle craft
    crane crash crate crater crawl crayon crazy cream create credit creek creep crest crew cricket crisp critic
    crop cross crouch crowd crown crucial cruise crumb crunch crush crust crystal cube cuddle culture cup curb
    cure curious curl current curry curtain curve cushion custom cute cycle dad daily dairy daisy damage damp
    dance danger daring dark dash data date daughter dawn day deal debate debris decade decay deck decline decor
    deep deer defense define degree delay delight deliver demand denim dentist deny depart depend deposit depth
    deputy derby desert design desk detail detect device devote dial diamond diary dice diesel diet differ digital
    dignity dilemma dill dime dinner dinosaur diploma direct dirt disco dish dismiss display distance ditch diver
    divide dizzy dock doctor document dog doll dolphin domain dome donate donkey donor door dose double dough dove
    down dozen draft dragon drain drama draw drawer dream dress drift drill drink drip drive drop drum dry duck
    dune during dusk dust duty dwarf dynamic eager eagle early earn earth easel east easy echo eclipse ecology
    economy edge edit educate effort egg eight either elbow elder electric elegant element elephant elevator elite
    else embark embrace emerald emerge emotion employ empower empty enable enact end endorse enemy energy enforce
    engage engine enhance enjoy enlist enough enrich enroll ensure enter entire entry envelope episode equal equip
    erase erode erosion error erupt escape essay essence estate eternal evening event every evidence evoke evolve
    exact example excess exchange excite exclude excuse execute exercise exhaust exhibit exile exist exit exotic
    expand expect expire explain expose express extend extra eye fable fabric face faculty fade faint faith falcon
    fall false fame family famous fan fancy fantasy farm fashion father fatigue fault favorite feast feather
    feature federal fee feed feel female fence fern ferry festival fetch fever fiber fiction fiddle field fierce
    fig figure file film filter final find fine finger finish fire firm first fiscal fish fist fitness fix flag
    flame flannel flash flat flavor flee fleet flight flint flip float flock floor flora flour flower fluid flush
    flute fly foam focus fog foil fold folk follow food foot force forest forget fork fortune forum forward fossil
    foster found fox fragile frame freckle free freeze fresh friend fringe frog front frost frown frozen fruit
    fudge fuel full fun funnel funny furnace fury future gadget gain galaxy gallery game gap garage garbage garden
    garlic garment gas gasp gate gather gauge gaze gear gecko gelatin gem general genius genre gentle genuine
    gesture geyser ghost giant gift giggle ginger giraffe girl give glacier glad glance glare glass glide glimpse
    globe gloom glory glove glow glue goal goat goddess gold golf good goose gorilla gospel gossip govern gown
    grab grace grade grain grand grant grape graph grass gravity gravy great green grid grief grill grin grip
    grocery groove group grove grow grunt guard guess guest guide guilt guitar gulf gull gum gust gym habit hail
    hair half hall hammer hamster hand handle happy harbor hard hardy harp harsh harvest hat hatch have hawk
    hazard hazel head health heart heavy hedge hedgehog height hello helmet help hen herb herd hermit hero heron
    hidden high hike hill hint hip hire history hive hobby hockey hold hole holiday hollow holly home honey hood
    hook hope horn horse hose host hotel hour house hover hub huge human humble humor hundred hungry hunt hurdle
    hurry husband hybrid ice icicle icon idea identify idle igloo ignore image imitate immense immune impact
    impose improve impulse inch include income increase index indicate indigo indoor industry infant inform inhale
    inherit initial inject injury ink inlet inmate inner innocent input inquiry insect inside inspire install
    intact interest into invest invite involve iron island isolate issue item ivory ivy jacket jade jaguar jam jar
    jasmine jaw jazz jealous jeans jelly jersey jetty jewel jigsaw job jockey jog join joke jolly journey joy
    judge jug juice jumbo jump jungle junior juniper junk jury just kale kangaroo kayak keen keep kelp kernel
    kettle key keyboard kick kid kind kingdom kiosk kiss kit kitchen kite kitten kiwi knee knife knight knit knob
    knock knot know koala label labor lace ladder lady lagoon lake lamb lamp lance land lane language lantern lap
    laptop large lark laser last late latin laugh laundry lava law lawn layer lazy leader leaf league leap learn
    leather leave lecture ledge left leg legal legend leisure lemon lend length lens leopard lesson letter level
    lever liberty library license life lift light like lilac lily limb lime limit linen link lint lion lip liquid
    list little live lizard llama load loaf loan lobby lobster local lock lodge loft log logic lonely long loop
    lottery lotus loud lounge love loyal lucky luggage lumber lunar lunch luxury lyrics machine magic magnet maid
    mail main major make mallet mammal man manage mandate mango mansion mantle manual maple marble march margin
    marine market marmot marriage marsh mask mass master match material math matrix matter maximum maze meadow
    mean measure meat mechanic medal media melody melon melt member memory mention mentor menu mercy merge merit
    merry mesa mesh message metal method middle midnight milk mill mimic mind minimum mink minnow minor mint minus
    minute miracle mirror miss mistake mitten mix mixed mixture mobile moccasin model modify mom moment monitor
    monkey monster month moon moose moral more morning mosaic mosquito moss moth mother motion motor mountain
    mouse move movie much muffin mug mule multiply muscle museum mushroom music must mutual myself mystery myth
    naive name napkin narrow nation nature near neck need negative neglect neither nephew nerve nest net network
    neutral never news next nice nickel night nimble noble noise nominee noodle normal north nose notable note
    nothing notice novel now nuclear nugget number nurse nutmeg oak oasis oat obey object oblige obscure observe
    obtain obvious occur ocean october octopus odor offer office often oil okay old olive olympic omelet omit once
    one onion online only onyx open opera opinion oppose option orange orbit orchard orchid order ordinary organ
    orient original ornament orphan ostrich other otter outdoor outer output outside oval oven over owl own owner
    oxygen oyster ozone pace pact paddle page pagoda pail paint pair palace palm panda panel panic panther pantry
    paper parade parcel parent park parrot parsley party pass pasta pastry patch path patient patrol pattern pause
    pave paw payment peace peach peak peanut pear pearl pebble pecan pedal pelican pen penalty pencil penny people
    pepper perfect permit person pet petal phone photo phrase physical piano picnic picture piece pig pigeon pill
    pillow pilot pine pink pioneer pipe pitch pivot pixel pizza place plaid plain plan planet plank plant plastic
    plate play plaza pleat pledge pluck plug plum plunge plush poem poet point polar pole police polka pond pony
    pool popular porch portion position possible post potato pottery powder power practice praise prawn predict
    prefer prepare present pretty pretzel prevent price pride primary print priority prism private prize problem
    process produce profit program project promote proof property prosper protect proud provide prune public
    pudding puffin pull pulp pulse pumpkin punch pupil puppet puppy purchase purity purpose purse push put puzzle
    pyramid quail quality quantum quarry quarter quartz queen query quest question quick quiet quill quilt quince
    quit quiver quiz quote rabbit raccoon race rack radar radio radish raft rail rain raise raisin rally ramp
    ranch random range rapid rare rate rather raven raw razor ready real reason rebel rebuild recall receive
    recipe record recycle reduce reed reef reflect reform refuse region regret regular reject relax release relief
    rely remain remember remind remove render renew rent reopen repair repeat replace report require rescue
    resemble resist resource response result retire retreat return reunion reveal review reward rhythm rib ribbon
    rice rich ride ridge right rigid ring ripple risk ritual rival river road roast robin robot robust rocket
    rodeo romance roof rookie room rose rosemary rotate rough round route royal rubber ruby rude rug rule run
    runway rural rustic sad saddle sadness safe saffron sage sail salad salmon salon salt salute same sample sand
    sandal sapphire sardine satin satisfy sauce sausage save say scale scallop scan scare scarf scatter scene
    scheme school science scissors scooter scorpion scout scrap screen script scrub sea search season seat second
    secret section security seed seek segment select sell seminar senior sense sentence sequel series service
    session settle setup seven shadow shaft shallow shamrock share shark shawl shed shell sheriff shield shift
    shine ship shiver shock shoe shoot shop shore short shoulder shove shovel shrimp shrug shuffle shy sibling
    side siege sight sign silent silk silly silver similar simple since sing siren sister situate six size skate
    skein sketch ski skill skin skirt sky slab slam slate sled sleep sleeve slender slice slide slight slim slogan
    slope slot slow slush small smart smile smoke smooth snack snail snake snap sneaker sniff snow soap soccer
    social sock soda sofa soft solar soldier solid solution solve someone song soon sorbet sorry sort soul sound
    soup source south space spade spare spark sparrow spatial spawn speak special speed spell spend sphere spice
    spider spike spin spinach spiral spirit split spoil sponsor spoon sport spot spray spread spring spruce spy
    square squeeze squid squirrel stable stadium staff stage stairs stamp stand star start state stay steak steel
    stem step stereo stick still sting stitch stock stomach stone stool story stove strategy straw stream street
    strike strong struggle student stuff stumble style subject submit subway success such sudden suede suffer
    sugar suggest suit summer summit sun sunny sunset super supply supreme sure surface surge surprise surround
    survey suspect sustain swallow swamp swan swap swarm swear sweater sweet swift swim swing switch sword symbol
    symptom syrup system table tackle taco tadpole taffy tail talent talk tan tank tape target tarp tart task
    taste tattoo taxi teach teacup teak team teapot tell ten tenant tennis tent term test text thank that theme
    then theory there they thicket thimble thing this thistle thought three thrive throw thumb thunder thyme
    ticket tide tidy tiger tile tilt timber time tin tiny tip tired tissue title toast today toddler toe toffee
    together token tomato tomorrow tone tongue tonight tool tooth top topaz topic topple torch tornado tortoise
    toss total toucan tourist toward tower town toy track tractor trade traffic tragic trail train transfer trap
    trash travel tray treat tree trellis trend trial tribe trick trigger trim trip trolley trombone trophy trouble
    trout truck true truffle truly trumpet trunk trust truth try tube tuition tulip tumble tuna tundra tunnel
    turkey turn turnip turtle tutor tuxedo tweed twelve twenty twice twig twin twist two type typical umbrella
    unable unaware uncle uncover under undo unfair unfold unhappy unicorn uniform unique unit universe unknown
    unlock until unusual unveil update upgrade uphold upon upper upset urban urge usage use used useful useless
    usual utility vacant vacuum vague valid valley valve van vanilla vanish vapor various vase vast vault vehicle
    velvet vendor venture venue verb verify version very vessel veteran viable vibrant vicious victory video view
    village vine vintage viola violin virtual visa visit visual vital vivid vocal voice void volcano volume vote
    voyage wafer wage wagon waist wait walk wall walnut walrus waltz want warbler warm warrior wash wasp waste
    water wave way wealth wear weasel weather web wedding weekend weird welcome west wet whale what wheat wheel
    when where whip whisk whisper wicker wide width wife wild will willow win window wine wing wink winner winter
    wire wisdom wise wish witness wolf woman wombat wonder wood wool word work world worry worth wrap wreck wren
    wrestle wrist write wrong yacht yak yam yard yarn yawn year yellow yew yodel yoga yogurt yolk you young youth
    zebra zenith zero zest zigzag zinc zipper zither zone zoo zoom
    """.split(whereSeparator: \.isWhitespace).map(String.init)
}
