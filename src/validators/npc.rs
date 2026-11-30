use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
};

use super::Context;
use crate::{
    context::Mode,
    handlers::Handler,
    util::{ci_starts_with, is_autocalc, is_dead, update_or_insert},
};
use codegen::get_bodypart_data;
use tes3::esp::{BodypartId, FixedString, Npc, NpcFlags, TES3Object};

pub struct NpcValidator {
    slave_bracers: i32,
    uniques: HashMap<&'static str, UniqueNpc>,
    heads: HashMap<&'static str, RulesPredicate>,
    hairs: HashMap<&'static str, RulesPredicate>,
    items: HashMap<&'static str, RulesPredicate>,
}

const BOUNTY_ALARM: i8 = 100;
const HOSTILE: i8 = 70;
const KHAJIIT_ANIMATIONS: [&str; 3] = ["t_els_ohmes-raht", "t_els_suthay", "t_els_tojay"];
const KHAJIIT_F: &str = "epos_kha_upr_anim_f.nif";
const KHAJIIT_M: &str = "epos_kha_upr_anim_m.nif";
const TSAESCI: &str = "pi_tsa_base_anim.nif";
const NAGA: &str = "argonian_swimkna.nif";

fn check_racial_animations(npc: &Npc) {
    if npc.race.eq_ignore_ascii_case("T_Aka_Tsaesci") {
        if !npc.mesh.eq_ignore_ascii_case(TSAESCI) {
            println!("Npc {} is not using animation {}", npc.id, TSAESCI);
        }
        return;
    } else if npc.race.eq_ignore_ascii_case("T_Bkm_Naga") {
        if !npc.mesh.eq_ignore_ascii_case(NAGA) {
            println!("Npc {} is not using animation {}", npc.id, NAGA);
        }
        return;
    }
    let requires_animations = KHAJIIT_ANIMATIONS.contains(&npc.race.to_ascii_lowercase().as_str());
    let mesh = &npc.mesh;
    if requires_animations {
        let male = !npc.npc_flags.contains(NpcFlags::FEMALE);
        let target = if male { KHAJIIT_M } else { KHAJIIT_F };
        if !mesh.eq_ignore_ascii_case(target) {
            println!("Npc {} is not using animation {}", npc.id, target);
        }
    } else if mesh.eq_ignore_ascii_case(KHAJIIT_F) || mesh.eq_ignore_ascii_case(KHAJIIT_M) {
        println!("Npc {} has animation {}", npc.id, mesh);
    }
}

fn is_special_ordinator(npc: &Npc) -> bool {
    for (_, item) in &npc.inventory {
        if item.0.eq_ignore_ascii_case("Indoril_Almalexia_Cuirass")
            || item.0.eq_ignore_ascii_case("Indoril_Almalexia_helmet")
            || item.0.eq_ignore_ascii_case("Indoril_MH_Guard_Cuirass")
            || item.0.eq_ignore_ascii_case("Indoril_MH_Guard_helmet")
            || item.0.eq_ignore_ascii_case("T_De_Necrom_Cuirass_01")
            || item.0.eq_ignore_ascii_case("T_De_Necrom_Cuirass_02")
            || item.0.eq_ignore_ascii_case("T_De_Necrom_Helm_01")
        {
            return true;
        }
    }
    false
}

fn is_ordinator(npc: &Npc) -> bool {
    if npc.class.eq_ignore_ascii_case("Ordinator") {
        return true;
    } else if npc.faction.eq_ignore_ascii_case("Temple") {
        for (_, item) in &npc.inventory {
            if item.0.eq_ignore_ascii_case("indoril cuirass")
                || item.0.eq_ignore_ascii_case("indoril helmet")
            {
                return true;
            }
        }
    }
    false
}

impl Handler<'_> for NpcValidator {
    fn on_record(&mut self, context: &Context, record: &TES3Object) {
        self.slave_bracers = 0;
        if let TES3Object::Npc(npc) = record {
            self.check_bodyparts(npc, &context.mode);
            if !context.mode.is_morrowind() && is_autocalc(npc) {
                println!("Npc {} has auto calculated stats and spells", npc.id);
            }
            if !is_dead(record) {
                let ai = &npc.ai_data;
                if ai.fight >= HOSTILE && ai.alarm >= BOUNTY_ALARM {
                    println!(
                        "Npc {} reports crimes despite having {} fight",
                        npc.id, ai.fight
                    );
                }
                if (ai.alarm < BOUNTY_ALARM) && npc.class.eq_ignore_ascii_case("guard") {
                    println!(
                        "Npc {} does not report crimes despite being a guard",
                        npc.id
                    );
                }
                if npc.ai_packages.is_empty() {
                    println!("Npc {} does not have any AI packages", npc.id);
                }
                if npc.faction.eq_ignore_ascii_case("T_Mw_Ordinators") {
                    if ci_starts_with(&npc.id, "TR_m0_") || is_special_ordinator(npc) {
                        println!(
                            "Npc {} should not belong to faction {}",
                            npc.id, npc.faction
                        );
                    }
                } else if context.mode == Mode::TR
                    && !npc.name.contains("Ordinator")
                    && is_ordinator(npc)
                {
                    println!("Npc {} should belong to faction T_Mw_Ordinators", npc.id);
                }
            }
            check_racial_animations(npc);
        }
    }

    fn on_inventory(
        &mut self,
        context: &Context,
        record: &TES3Object,
        entry: &(i32, FixedString<32>),
    ) {
        if let TES3Object::Npc(npc) = record {
            if self.slave_bracers <= 1
                && (entry.1.eq_ignore_ascii_case("slave_bracer_left")
                    || entry.1.eq_ignore_ascii_case("slave_bracer_right"))
            {
                self.slave_bracers += entry.0.abs();
                if self.slave_bracers > 1 {
                    println!("Npc {} has multiple slave bracers", npc.id);
                }
            }
            self.check_item_rules(npc, entry.1.as_str(), &context.mode);
        }
    }
}

enum Rule {
    In(Vec<&'static str>),
    NotIn(Vec<&'static str>),
    Equality(&'static str),
}

impl Rule {
    fn test(&self, value: &str) -> bool {
        match self {
            Rule::In(values) => values.iter().any(|v| v.eq_ignore_ascii_case(value)),
            Rule::NotIn(values) => values.iter().all(|v| !v.eq_ignore_ascii_case(value)),
            Rule::Equality(v) => v.eq_ignore_ascii_case(value),
        }
    }
}

enum FieldRule {
    Class(Rule),
    Faction(Rule),
    Id(Rule),
    Mode(Rule),
}

trait Testable {
    fn test(&self, npc: &Npc, mode: &Mode) -> bool;
}

impl Testable for FieldRule {
    fn test(&self, npc: &Npc, mode: &Mode) -> bool {
        match self {
            FieldRule::Class(rule) => rule.test(&npc.class),
            FieldRule::Faction(rule) => rule.test(&npc.faction),
            FieldRule::Id(rule) => rule.test(&npc.id),
            FieldRule::Mode(rule) => rule.test(mode.name()),
        }
    }
}

struct FieldRules {
    rules: Vec<FieldRule>,
}

impl Testable for FieldRules {
    fn test(&self, npc: &Npc, mode: &Mode) -> bool {
        !self.rules.iter().any(|r| !r.test(npc, mode))
    }
}
struct RulesPredicate {
    rules: Vec<Rc<dyn Testable>>,
    name: Option<&'static str>,
}

impl Testable for RulesPredicate {
    fn test(&self, npc: &Npc, mode: &Mode) -> bool {
        self.rules.iter().any(|r| r.test(npc, mode))
    }
}

struct SomeRules {
    rules: Vec<FieldRules>,
}

impl Testable for SomeRules {
    fn test(&self, npc: &Npc, mode: &Mode) -> bool {
        self.rules.iter().any(|r| r.test(npc, mode))
    }
}

#[derive(Default)]
struct UniqueNpc {
    head: Option<&'static str>,
    hair: Option<&'static str>,
}

struct RulesParser {
    uniques: HashMap<&'static str, UniqueNpc>,
    heads: HashMap<&'static str, RulesPredicate>,
    hairs: HashMap<&'static str, RulesPredicate>,
    items: HashMap<&'static str, RulesPredicate>,
    rulesets: HashMap<&'static str, Rc<SomeRules>>,
}

impl RulesParser {
    fn new() -> Self {
        Self {
            uniques: HashMap::new(),
            heads: HashMap::new(),
            hairs: HashMap::new(),
            items: HashMap::new(),
            rulesets: HashMap::new(),
        }
    }

    fn parse_rules(
        &mut self,
        values: Vec<Vec<FieldRule>>,
        params: Option<(BodypartId, &'static str)>,
    ) -> Result<SomeRules, String> {
        let mut out = SomeRules { rules: Vec::new() };
        for equality in values {
            for rule in &equality {
                if let FieldRule::Id(id_rule) = rule {
                    if let Some((part, model)) = params {
                        if let Rule::Equality(id) = &id_rule {
                            update_or_insert(&mut self.uniques, id, |u| {
                                if part == BodypartId::Hair {
                                    u.hair = Some(model);
                                } else if part == BodypartId::Head {
                                    u.head = Some(model);
                                }
                            });
                        }
                    }
                    break;
                }
            }
            if !equality.is_empty() {
                out.rules.push(FieldRules { rules: equality });
            }
        }
        Ok(out)
    }

    #[allow(clippy::type_complexity)]
    fn parse_part(
        &mut self,
        definitions: Vec<(
            &'static str,
            Option<&'static str>,
            Option<Vec<Vec<FieldRule>>>,
        )>,
        part: BodypartId,
    ) -> Result<(), String> {
        for (model, ruleset, rules_opt) in definitions {
            let mut predicate = RulesPredicate {
                rules: Vec::new(),
                name: ruleset,
            };
            if let Some(rules) = rules_opt {
                predicate
                    .rules
                    .push(Rc::new(self.parse_rules(rules, Some((part, model)))?))
            }
            if let Some(name) = ruleset {
                if let Some(ruleset) = self.rulesets.get(name) {
                    predicate.rules.push(ruleset.clone());
                }
            }
            if part == BodypartId::Hair {
                self.hairs.insert(model, predicate);
            } else if part == BodypartId::Head {
                self.heads.insert(model, predicate);
            } else {
                self.items.insert(model, predicate);
            }
        }
        Ok(())
    }

    fn parse_rulesets(
        &mut self,
        rulesets: Vec<(&'static str, Vec<Vec<FieldRule>>)>,
    ) -> Result<(), String> {
        for (name, rules) in rulesets {
            let parsed = self.parse_rules(rules, None)?;
            self.rulesets.insert(name, Rc::new(parsed));
        }
        Ok(())
    }
}

impl NpcValidator {
    pub fn new() -> Result<Self, String> {
        let (rulesets, head, hair, items) = get_bodypart_data!();
        let mut parser = RulesParser::new();
        parser.parse_rulesets(rulesets)?;
        parser.parse_part(head, BodypartId::Head)?;
        parser.parse_part(hair, BodypartId::Hair)?;
        parser.parse_part(items, BodypartId::Tail)?;
        Ok(Self {
            slave_bracers: 0,
            uniques: parser.uniques,
            heads: parser.heads,
            hairs: parser.hairs,
            items: parser.items,
        })
    }

    fn check_bodyparts(&self, npc: &Npc, mode: &Mode) {
        self.check_part_rules(npc, &npc.hair, &self.hairs, "hair", mode);
        self.check_part_rules(npc, &npc.head, &self.heads, "head", mode);
        if let Some(unique) = self.uniques.get(npc.id.to_ascii_lowercase().as_str()) {
            self.check_part(npc, &npc.hair, &unique.hair, "hair");
            self.check_part(npc, &npc.head, &unique.head, "head");
        }
    }

    fn check_part_rules(
        &self,
        npc: &Npc,
        part_id: &str,
        rules: &HashMap<&'static str, RulesPredicate>,
        name: &str,
        mode: &Mode,
    ) {
        let bodypart = part_id.to_lowercase();
        if let Some(rule) = rules.get(bodypart.as_str()) {
            if !rule.test(npc, mode) {
                if let Some(name) = rule.name {
                    println!("Npc {} is using {} {} ({})", npc.id, name, part_id, name);
                } else {
                    println!("Npc {} is using {} {}", npc.id, name, part_id);
                }
            }
        }
    }

    fn check_part(&self, npc: &Npc, actual: &str, expected: &Option<&'static str>, name: &str) {
        if let Some(expid) = expected {
            if expid.eq_ignore_ascii_case(actual) {
                return;
            }
            println!("Npc {} is not using unique {} {}", npc.id, name, expid);
        }
    }

    pub fn get_unique_heads(&self) -> HashSet<&'static str> {
        let mut set = HashSet::new();
        for (id, unique) in &self.uniques {
            if unique.head.is_some() {
                set.insert(*id);
            }
        }
        set
    }

    fn check_item_rules(&self, npc: &Npc, item_id: &str, mode: &Mode) {
        let item = item_id.to_lowercase();
        if let Some(rule) = self.items.get(item.as_str()) {
            if !rule.test(npc, mode) {
                if let Some(name) = rule.name {
                    println!("Npc {} has item {} ({})", npc.id, item_id, name);
                } else {
                    println!("Npc {} has item {}", npc.id, item_id);
                }
            }
        }
    }
}
