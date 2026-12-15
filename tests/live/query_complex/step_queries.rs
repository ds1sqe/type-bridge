//! The same persons and employments as `step_queries.ts`, joined through
//! the same relations at each width.
use models::*;
use type_bridge::step::{Binding, Read, Rows, Stage, plan};

/// The join's stages, ending in the employment. A plan keeps every stage's
/// match and a repeated stage adds nothing, so each relation joins by ending
/// a nested plan in the employment again.
pub type Joined = Rows<Employment, Read, AppSchema>;

fn join(
    joined: Joined,
    stage: impl Stage<Schema = AppSchema, Kind = Read>,
    employment: &Binding<Employment>,
) -> Joined {
    plan((joined, stage, employment.clone()))
}

/// Both selected bindings and the stages that connect them at `width`.
pub fn step_join(width: u32) -> (Binding<PersonFamily>, Binding<Employment>, Joined) {
    let mut person = Person::where_(
        Person::TAG
            .eq("a")
            .and(Person::TAG.eq("z"))
            .and(Person::SCORE.ge(20))
            .and(
                Person::IDENTIFIER
                    .starts_with("P")
                    .or(Person::IDENTIFIER.starts_with("W")),
            ),
    );
    let mut employment = Employment::where_(
        Employment::WORKER
            .eq(&person)
            .and(Employment::NOTE.is_present())
            .and(!Employment::NOTE.starts_with("cross-")),
    );
    let company = Company::where_(Company::IDENTIFIER.starts_with("C"));
    if width >= 4 {
        employment = employment.where_(Employment::EMPLOYER.eq(&company));
    }
    let mut joined = plan((employment.clone(),));
    if width >= 4 {
        let mut membership = Membership::where_(Membership::MEMBER.eq(&person));
        if width >= 6 {
            let department = Department::where_(!Department::BLOCKED.eq(true));
            membership = membership.where_(Membership::DEPARTMENT.eq(&department));
            let mut located = Located::where_(Located::DEPARTMENT.eq(&department));
            if width >= 8 {
                let office = Office::where_(Office::SITE.contains("north"));
                located = located.where_(Located::OFFICE.eq(&office));
                let company_office = CompanyOffice::where_(
                    CompanyOffice::COMPANY
                        .eq(&company)
                        .and(CompanyOffice::OFFICE.eq(&office)),
                );
                joined = join(joined, company_office, &employment);
            }
            joined = join(joined, located, &employment);
        }
        joined = join(joined, membership, &employment);
    }
    if width >= 10 {
        let project = Project::where_(Project::PRIORITY.ge(1));
        let assignment = Assignment::where_(
            Assignment::WORKER
                .eq(&person)
                .and(Assignment::PROJECT.eq(&project)),
        );
        joined = join(joined, assignment, &employment);
        person = person.where_(Person::SCORE.ge(project.priority()));
        if width >= 12 {
            let task = Task::where_(
                Task::DONE
                    .eq(false)
                    .or(Task::IDENTIFIER.starts_with("T0008")),
            );
            let project_task = ProjectTask::where_(
                ProjectTask::PROJECT
                    .eq(&project)
                    .and(ProjectTask::TASK.eq(&task)),
            );
            joined = join(joined, project_task, &employment);
        }
    }
    (person, employment, joined)
}
