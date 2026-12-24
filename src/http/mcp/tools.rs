//! The tools of the MCP server. Each one is a mirror of an API route: it
//! calls the same method of [`Corg`] and answers with the same JSON.
//!
//! Left out on purpose: what only the Owner does, reading a purchase or
//! return again from its document, removing a document, and anything that
//! permanently removes a purchase or return. No tool takes an argument
//! that reaches one of these.

use axum::http::request::Parts;
use base64::{Engine, engine::general_purpose::STANDARD};
use rmcp::{
    ServerHandler,
    handler::server::{tool::Extension, wrapper::Parameters},
    model::CallToolResult,
    tool, tool_handler, tool_router,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::ConnectedAs;
use crate::{
    app::{
        Corg, Error,
        connections::Kind,
        memberships::MembershipDetails,
        online_orders::{OnlineOrderDetails, Progress},
        price_adjustments::PriceAdjustmentDetails,
        products::{CategoryDetails, ProductChanges},
        purchases::WarehousePurchaseDetails,
        returns::{ChosenPurchaseLine, ReturnDetails},
    },
    db::person,
    http::api::{imports::imported, refusal},
};

#[derive(Clone)]
pub(super) struct Tools {
    corg: Corg,
}

impl Tools {
    pub(super) fn new(corg: Corg) -> Self {
        Self { corg }
    }
}

/// What a tool answers: the JSON its API route answers with, or the
/// refusal its API route gives.
fn answer<T: Serialize>(result: Result<T, Error>) -> CallToolResult {
    match result {
        Ok(done) => CallToolResult::structured(json!(done)),
        Err(error) => CallToolResult::structured_error(refusal(&error).1),
    }
}

/// The person whose connection code the request carried.
fn connected_as(request: &Parts) -> Option<&person::Model> {
    let ConnectedAs(person) = request.extensions.get()?;
    Some(person)
}

/// Refuses a call that did not come through `/mcp`, where every request
/// has a person.
fn not_connected() -> CallToolResult {
    answer::<()>(Err(Error::NotConnected(Kind::AiClient)))
}

#[derive(Deserialize, JsonSchema)]
struct PurchaseId {
    /// The id of the purchase.
    purchase_id: i32,
}

#[derive(Deserialize, JsonSchema)]
struct ReturnId {
    /// The id of the return.
    return_id: i32,
}

#[derive(Deserialize, JsonSchema)]
struct ProductId {
    /// The id of the product. It is not the item number.
    product_id: i32,
}

#[derive(Deserialize, JsonSchema)]
struct RenameMembership {
    /// The id of the membership.
    membership_id: i32,
    #[serde(flatten)]
    details: MembershipDetails,
}

#[derive(Deserialize, JsonSchema)]
struct CardholderOnMembership {
    /// The id of the membership.
    membership_id: i32,
    /// The id of the person, as the Cardholders of the memberships show it.
    person_id: i32,
}

#[derive(Deserialize, JsonSchema)]
struct CorrectPurchase {
    /// The id of the Warehouse Purchase.
    purchase_id: i32,
    #[serde(flatten)]
    details: WarehousePurchaseDetails,
}

#[derive(Deserialize, JsonSchema)]
struct CorrectOnlineOrder {
    /// The id of the purchase that is the Online Order.
    purchase_id: i32,
    #[serde(flatten)]
    details: OnlineOrderDetails,
}

#[derive(Deserialize, JsonSchema)]
struct ChangeProgress {
    /// The id of the purchase that is the Online Order.
    purchase_id: i32,
    /// The id of the purchase line.
    purchase_line_id: i32,
    #[serde(flatten)]
    progress: Progress,
}

#[derive(Deserialize, JsonSchema)]
struct ChangeProduct {
    /// The id of the product. It is not the item number.
    product_id: i32,
    #[serde(flatten)]
    changes: ProductChanges,
}

#[derive(Deserialize, JsonSchema)]
struct RenameCategory {
    /// The id of the category.
    category_id: i32,
    #[serde(flatten)]
    details: CategoryDetails,
}

#[derive(Deserialize, JsonSchema)]
struct CorrectReturn {
    /// The id of the return.
    return_id: i32,
    #[serde(flatten)]
    details: ReturnDetails,
}

#[derive(Deserialize, JsonSchema)]
struct ReturnLine {
    /// The id of the return.
    return_id: i32,
    /// The id of the return line.
    return_line_id: i32,
}

#[derive(Deserialize, JsonSchema)]
struct ConfirmMatch {
    /// The id of the return.
    return_id: i32,
    /// The id of the return line.
    return_line_id: i32,
    #[serde(flatten)]
    chosen: ChosenPurchaseLine,
}

#[derive(Deserialize, JsonSchema)]
struct RecordPriceAdjustment {
    /// The id of the purchase.
    purchase_id: i32,
    /// The id of the purchase line the money was given back on.
    purchase_line_id: i32,
    #[serde(flatten)]
    details: PriceAdjustmentDetails,
}

#[derive(Deserialize, JsonSchema)]
struct PriceAdjustmentOnLine {
    /// The id of the purchase.
    purchase_id: i32,
    /// The id of the purchase line.
    purchase_line_id: i32,
    /// The id of the Price Adjustment.
    price_adjustment_id: i32,
}

#[derive(Deserialize, JsonSchema)]
struct CorrectPriceAdjustment {
    /// The id of the purchase.
    purchase_id: i32,
    /// The id of the purchase line.
    purchase_line_id: i32,
    /// The id of the Price Adjustment.
    price_adjustment_id: i32,
    #[serde(flatten)]
    details: PriceAdjustmentDetails,
}

/// A file as an AI client gives it.
#[derive(Deserialize, JsonSchema)]
struct GivenFile {
    /// What the file is called, such as `receipt.pdf`.
    name: String,
    /// The bytes of the file, in base64.
    content_base64: String,
}

impl GivenFile {
    /// The bytes of the file.
    fn contents(&self) -> Result<Vec<u8>, Error> {
        // A person or a client may have wrapped the lines.
        let packed: String = self.content_base64.split_whitespace().collect();
        STANDARD.decode(packed).map_err(|_| {
            Error::Invalid("Give the bytes of the file in base64, in content_base64.".to_owned())
        })
    }
}

#[derive(Deserialize, JsonSchema)]
struct AttachToPurchase {
    /// The id of the purchase.
    purchase_id: i32,
    #[serde(flatten)]
    given: GivenFile,
}

#[derive(Deserialize, JsonSchema)]
struct AttachToReturn {
    /// The id of the return.
    return_id: i32,
    #[serde(flatten)]
    given: GivenFile,
}

#[derive(Deserialize, JsonSchema)]
struct ImportFile {
    /// The membership the purchase or return was made on. It can be left
    /// out when the household has one membership.
    #[serde(default)]
    membership_id: Option<i32>,
    #[serde(flatten)]
    given: GivenFile,
}

#[derive(Deserialize, JsonSchema)]
struct DeletePurchase {
    /// The id of the purchase.
    purchase_id: i32,
    /// Says to go on although return lines with a confirmed match to the
    /// purchase become Unmatched.
    #[serde(default)]
    unmatch: bool,
}

#[tool_router]
impl Tools {
    #[tool(
        description = "Shows the household at a glance: how many purchases and returns Need Review, how many return lines are Unmatched, the Online Order lines that are Ordered or Shipped, the Price Paid, refunds and Price Adjustments of this month and this year, what is Kept, and the newest purchases and returns.",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn get_dashboard(&self) -> CallToolResult {
        answer(self.corg.dashboard().await)
    }

    #[tool(
        description = "Lists what is Kept: each product that the household received and has not returned, with the quantity Kept and the purchase lines it is on. Purchases that Need Review or are in Trash do not count.",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn list_kept(&self) -> CallToolResult {
        answer(self.corg.kept().await)
    }

    #[tool(
        description = "Lists the Costco warehouses that a Warehouse Purchase can name: those the household bought at before, and every Costco US warehouse.",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn list_warehouses(&self) -> CallToolResult {
        answer(self.corg.warehouse_choices().await)
    }

    #[tool(
        description = "Lists the household's Costco memberships, each with its Cardholders.",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn list_memberships(&self) -> CallToolResult {
        answer(self.corg.memberships_with_cardholders().await)
    }

    #[tool(
        description = "Adds a Costco membership that purchases and returns can be made on.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    async fn add_membership(
        &self,
        Parameters(details): Parameters<MembershipDetails>,
    ) -> CallToolResult {
        answer(self.corg.add_membership(details).await)
    }

    #[tool(
        description = "Renames a membership.",
        annotations(
            read_only_hint = false,
            destructive_hint = true,
            open_world_hint = false
        )
    )]
    async fn rename_membership(
        &self,
        Parameters(RenameMembership {
            membership_id,
            details,
        }): Parameters<RenameMembership>,
    ) -> CallToolResult {
        answer(self.corg.rename_membership(membership_id, details).await)
    }

    #[tool(
        description = "Puts a person of the household on a membership as a Cardholder. A membership has at most two Cardholders.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    async fn add_cardholder(
        &self,
        Parameters(CardholderOnMembership {
            membership_id,
            person_id,
        }): Parameters<CardholderOnMembership>,
    ) -> CallToolResult {
        answer(self.corg.add_cardholder(membership_id, person_id).await)
    }

    #[tool(
        description = "Takes a Cardholder off a membership. The person stays in the household.",
        annotations(
            read_only_hint = false,
            destructive_hint = true,
            open_world_hint = false
        )
    )]
    async fn remove_cardholder(
        &self,
        Parameters(CardholderOnMembership {
            membership_id,
            person_id,
        }): Parameters<CardholderOnMembership>,
    ) -> CallToolResult {
        let removed = self.corg.remove_cardholder(membership_id, person_id).await;
        answer(removed.map(|()| json!({})))
    }

    #[tool(
        description = "Lists the household's purchases, Warehouse Purchases and Online Orders, newest first. Purchases in Trash are left out.",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn list_purchases(&self) -> CallToolResult {
        answer(self.corg.purchases().await)
    }

    #[tool(
        description = "Shows one purchase with its purchase lines: for each line the product, quantity, price, discounts, Price Paid, Price Adjustments and, on an Online Order, its progress.",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn get_purchase(
        &self,
        Parameters(PurchaseId { purchase_id }): Parameters<PurchaseId>,
    ) -> CallToolResult {
        answer(self.corg.purchase(purchase_id).await)
    }

    #[tool(
        description = "Records a Warehouse Purchase: a purchase made in person at a Costco warehouse. Amounts are whole cents. The person who connected this AI client is shown as who added it.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    async fn record_warehouse_purchase(
        &self,
        Parameters(details): Parameters<WarehousePurchaseDetails>,
        Extension(request): Extension<Parts>,
    ) -> CallToolResult {
        let Some(person) = connected_as(&request) else {
            return not_connected();
        };
        answer(self.corg.record_warehouse_purchase(person, details).await)
    }

    #[tool(
        description = "Corrects a Warehouse Purchase. Give all of it again: what is given replaces what is recorded, and a purchase line that is left out is taken off the purchase.",
        annotations(
            read_only_hint = false,
            destructive_hint = true,
            open_world_hint = false
        )
    )]
    async fn correct_warehouse_purchase(
        &self,
        Parameters(CorrectPurchase {
            purchase_id,
            details,
        }): Parameters<CorrectPurchase>,
    ) -> CallToolResult {
        answer(self.corg.correct_purchase(purchase_id, details).await)
    }

    #[tool(
        description = "Records an Online Order: a purchase placed on costco.com, identified by its order number. Its purchase lines start as Ordered. Amounts are whole cents. The person who connected this AI client is shown as who added it.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    async fn record_online_order(
        &self,
        Parameters(details): Parameters<OnlineOrderDetails>,
        Extension(request): Extension<Parts>,
    ) -> CallToolResult {
        let Some(person) = connected_as(&request) else {
            return not_connected();
        };
        answer(self.corg.record_online_order(person, details).await)
    }

    #[tool(
        description = "Corrects an Online Order. Give all of it again: what is given replaces what is recorded, and a purchase line that is left out is taken off the order.",
        annotations(
            read_only_hint = false,
            destructive_hint = true,
            open_world_hint = false
        )
    )]
    async fn correct_online_order(
        &self,
        Parameters(CorrectOnlineOrder {
            purchase_id,
            details,
        }): Parameters<CorrectOnlineOrder>,
    ) -> CallToolResult {
        answer(self.corg.correct_online_order(purchase_id, details).await)
    }

    #[tool(
        description = "Sets the progress of one purchase line of an Online Order: how much of its quantity is Ordered, Shipped, Delivered and Cancelled. The four add up to the quantity of the line. What is Delivered is Kept.",
        annotations(
            read_only_hint = false,
            destructive_hint = true,
            open_world_hint = false
        )
    )]
    async fn change_progress(
        &self,
        Parameters(ChangeProgress {
            purchase_id,
            purchase_line_id,
            progress,
        }): Parameters<ChangeProgress>,
    ) -> CallToolResult {
        let changed = self
            .corg
            .change_progress(purchase_id, purchase_line_id, progress);
        answer(changed.await)
    }

    #[tool(
        description = "Shows one product with its category and every purchase line it is on, with the Price Paid of each.",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn get_product(
        &self,
        Parameters(ProductId { product_id }): Parameters<ProductId>,
    ) -> CallToolResult {
        answer(self.corg.product(product_id).await)
    }

    #[tool(
        description = "Changes the name of a product, its category, or whether it is a Service. What is left out stays as it is.",
        annotations(
            read_only_hint = false,
            destructive_hint = true,
            open_world_hint = false
        )
    )]
    async fn change_product(
        &self,
        Parameters(ChangeProduct {
            product_id,
            changes,
        }): Parameters<ChangeProduct>,
    ) -> CallToolResult {
        answer(self.corg.change_product(product_id, changes).await)
    }

    #[tool(
        description = "Lists the categories a product can be in.",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn list_categories(&self) -> CallToolResult {
        answer(self.corg.categories().await)
    }

    #[tool(
        description = "Adds a category that products can be put in.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    async fn add_category(
        &self,
        Parameters(details): Parameters<CategoryDetails>,
    ) -> CallToolResult {
        answer(self.corg.add_category(details).await)
    }

    #[tool(
        description = "Renames a category, for every product in it.",
        annotations(
            read_only_hint = false,
            destructive_hint = true,
            open_world_hint = false
        )
    )]
    async fn rename_category(
        &self,
        Parameters(RenameCategory {
            category_id,
            details,
        }): Parameters<RenameCategory>,
    ) -> CallToolResult {
        answer(self.corg.rename_category(category_id, details).await)
    }

    #[tool(
        description = "Lists the household's returns, newest first. Returns in Trash are left out.",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn list_returns(&self) -> CallToolResult {
        answer(self.corg.returns().await)
    }

    #[tool(
        description = "Shows one return with its return lines. A line with a confirmed match names its purchase line. An Unmatched line comes with its Suggested Match, if Corg has one.",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn get_return(
        &self,
        Parameters(ReturnId { return_id }): Parameters<ReturnId>,
    ) -> CallToolResult {
        answer(self.corg.a_return(return_id).await)
    }

    #[tool(
        description = "Records a return: goods taken back to Costco for a refund. Its return lines start Unmatched, so it changes nothing about what is Kept until a match is confirmed. Amounts are whole cents. The person who connected this AI client is shown as who added it.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    async fn record_return(
        &self,
        Parameters(details): Parameters<ReturnDetails>,
        Extension(request): Extension<Parts>,
    ) -> CallToolResult {
        let Some(person) = connected_as(&request) else {
            return not_connected();
        };
        answer(self.corg.record_return(person, details).await)
    }

    #[tool(
        description = "Corrects a return. Give all of it again: what is given replaces what is recorded, and a return line that is left out is taken off the return.",
        annotations(
            read_only_hint = false,
            destructive_hint = true,
            open_world_hint = false
        )
    )]
    async fn correct_return(
        &self,
        Parameters(CorrectReturn { return_id, details }): Parameters<CorrectReturn>,
    ) -> CallToolResult {
        answer(self.corg.correct_return(return_id, details).await)
    }

    #[tool(
        description = "Lists the Unmatched return lines: those whose purchase line no person has confirmed yet. Each comes with its Suggested Match, the purchase line Corg proposes, if it has one.",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn list_unmatched_return_lines(&self) -> CallToolResult {
        answer(self.corg.unmatched_return_lines().await)
    }

    #[tool(
        description = "Confirms the purchase line that a return line came from. From then on the returned quantity is no longer Kept. Confirm a Suggested Match only when the person agrees with it. The person who connected this AI client is recorded as who confirmed.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    async fn confirm_match(
        &self,
        Parameters(ConfirmMatch {
            return_id,
            return_line_id,
            chosen,
        }): Parameters<ConfirmMatch>,
        Extension(request): Extension<Parts>,
    ) -> CallToolResult {
        let Some(person) = connected_as(&request) else {
            return not_connected();
        };
        let confirmed = self
            .corg
            .confirm_match(person, return_id, return_line_id, chosen);
        answer(confirmed.await)
    }

    #[tool(
        description = "Undoes the confirmed match of a return line. The line is Unmatched again and its quantity counts as Kept again.",
        annotations(
            read_only_hint = false,
            destructive_hint = true,
            open_world_hint = false
        )
    )]
    async fn undo_match(
        &self,
        Parameters(ReturnLine {
            return_id,
            return_line_id,
        }): Parameters<ReturnLine>,
    ) -> CallToolResult {
        answer(self.corg.undo_match(return_id, return_line_id).await)
    }

    #[tool(
        description = "Records a Price Adjustment on a purchase line: money Costco gave back on goods the household keeps. It is not a return. The Price Adjustments of a line never come to more than its Price Paid.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    async fn record_price_adjustment(
        &self,
        Parameters(RecordPriceAdjustment {
            purchase_id,
            purchase_line_id,
            details,
        }): Parameters<RecordPriceAdjustment>,
    ) -> CallToolResult {
        let recorded = self
            .corg
            .record_price_adjustment(purchase_id, purchase_line_id, details);
        answer(recorded.await)
    }

    #[tool(
        description = "Corrects the date or the amount of a Price Adjustment.",
        annotations(
            read_only_hint = false,
            destructive_hint = true,
            open_world_hint = false
        )
    )]
    async fn correct_price_adjustment(
        &self,
        Parameters(CorrectPriceAdjustment {
            purchase_id,
            purchase_line_id,
            price_adjustment_id,
            details,
        }): Parameters<CorrectPriceAdjustment>,
    ) -> CallToolResult {
        let corrected = self.corg.correct_price_adjustment(
            purchase_id,
            purchase_line_id,
            price_adjustment_id,
            details,
        );
        answer(corrected.await)
    }

    #[tool(
        description = "Takes a Price Adjustment off its purchase line, for one that was recorded by mistake.",
        annotations(
            read_only_hint = false,
            destructive_hint = true,
            open_world_hint = false
        )
    )]
    async fn remove_price_adjustment(
        &self,
        Parameters(PriceAdjustmentOnLine {
            purchase_id,
            purchase_line_id,
            price_adjustment_id,
        }): Parameters<PriceAdjustmentOnLine>,
    ) -> CallToolResult {
        let removed =
            self.corg
                .remove_price_adjustment(purchase_id, purchase_line_id, price_adjustment_id);
        answer(removed.await)
    }

    #[tool(
        description = "Lists the documents of a purchase: the receipt, order page or photo it was read from, and evidence added later. It gives their names and sizes, not their content.",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn list_purchase_documents(
        &self,
        Parameters(PurchaseId { purchase_id }): Parameters<PurchaseId>,
    ) -> CallToolResult {
        answer(self.corg.purchase_documents(purchase_id).await)
    }

    #[tool(
        description = "Lists the documents of a return: the receipt or photo it was read from, and evidence added later. It gives their names and sizes, not their content.",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn list_return_documents(
        &self,
        Parameters(ReturnId { return_id }): Parameters<ReturnId>,
    ) -> CallToolResult {
        answer(self.corg.return_documents(return_id).await)
    }

    #[tool(
        description = "Attaches a PDF, a JPEG or a PNG to a purchase as a document. Corg keeps it as it was given and reads nothing from it. The person who connected this AI client is shown as who added it.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    async fn attach_document_to_purchase(
        &self,
        Parameters(AttachToPurchase { purchase_id, given }): Parameters<AttachToPurchase>,
        Extension(request): Extension<Parts>,
    ) -> CallToolResult {
        let Some(person) = connected_as(&request) else {
            return not_connected();
        };
        let contents = match given.contents() {
            Ok(contents) => contents,
            Err(error) => return answer::<()>(Err(error)),
        };
        let attached = self
            .corg
            .attach_document(person, purchase_id, &given.name, contents);
        answer(attached.await)
    }

    #[tool(
        description = "Attaches a PDF, a JPEG or a PNG to a return as a document. Corg keeps it as it was given and reads nothing from it. The person who connected this AI client is shown as who added it.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    async fn attach_document_to_return(
        &self,
        Parameters(AttachToReturn { return_id, given }): Parameters<AttachToReturn>,
        Extension(request): Extension<Parts>,
    ) -> CallToolResult {
        let Some(person) = connected_as(&request) else {
            return not_connected();
        };
        let contents = match given.contents() {
            Ok(contents) => contents,
            Err(error) => return answer::<()>(Err(error)),
        };
        let attached =
            self.corg
                .attach_document_to_return(person, return_id, &given.name, contents);
        answer(attached.await)
    }

    #[tool(
        description = "Imports a Costco document as the purchase or the return it is the receipt of: a page saved from costco.com, its PDF, or a photo of a paper receipt. Corg reads it, records the purchase or return and keeps the document. What does not add up, or was read from a photo, Needs Review. A document that was imported before is not imported twice: the answer says so, also when its purchase or return is in Trash.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    async fn import_document(
        &self,
        Parameters(ImportFile {
            membership_id,
            given,
        }): Parameters<ImportFile>,
        Extension(request): Extension<Parts>,
    ) -> CallToolResult {
        let Some(person) = connected_as(&request) else {
            return not_connected();
        };
        let contents = match given.contents() {
            Ok(contents) => contents,
            Err(error) => return answer::<()>(Err(error)),
        };
        let import = self
            .corg
            .import_document(person, membership_id, &given.name, contents);
        answer(import.await.map(|import| imported(&import).1))
    }

    #[tool(
        description = "Lists the imported purchases and returns that Need Review: a person must check each before it counts, because its lines do not add up to the printed total or it was read from a photo.",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn list_needs_review(&self) -> CallToolResult {
        answer(self.corg.needs_review().await)
    }

    #[tool(
        description = "Approves a purchase that Needs Review, so that it counts. Approve only what the person has checked. Correct it first if it is wrong.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    async fn approve_purchase(
        &self,
        Parameters(PurchaseId { purchase_id }): Parameters<PurchaseId>,
    ) -> CallToolResult {
        answer(self.corg.approve_purchase(purchase_id).await)
    }

    #[tool(
        description = "Approves a return that Needs Review, so that it counts. Approve only what the person has checked. Correct it first if it is wrong.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    async fn approve_return(
        &self,
        Parameters(ReturnId { return_id }): Parameters<ReturnId>,
    ) -> CallToolResult {
        answer(self.corg.approve_return(return_id).await)
    }

    #[tool(
        description = "Deletes a purchase: it moves to Trash, where it stays for 30 days and can be restored. Nothing in Trash counts as Kept. When return lines have a confirmed match to the purchase, the tool refuses and says how many: call it again with unmatch set to true, and those lines become Unmatched.",
        annotations(
            read_only_hint = false,
            destructive_hint = true,
            open_world_hint = false
        )
    )]
    async fn delete_purchase(
        &self,
        Parameters(DeletePurchase {
            purchase_id,
            unmatch,
        }): Parameters<DeletePurchase>,
    ) -> CallToolResult {
        answer(self.corg.delete_purchase(purchase_id, unmatch).await)
    }

    #[tool(
        description = "Deletes a return: it moves to Trash, where it stays for 30 days and can be restored. Its confirmed matches are undone, so its quantities count as Kept again.",
        annotations(
            read_only_hint = false,
            destructive_hint = true,
            open_world_hint = false
        )
    )]
    async fn delete_return(
        &self,
        Parameters(ReturnId { return_id }): Parameters<ReturnId>,
    ) -> CallToolResult {
        answer(self.corg.delete_return(return_id).await)
    }

    #[tool(
        description = "Lists the purchases and returns in Trash, soonest to be permanently removed first, each with the time when Corg permanently removes it.",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn list_trash(&self) -> CallToolResult {
        answer(self.corg.trash().await)
    }

    #[tool(
        description = "Restores a purchase from Trash. The matches it had are confirmed again where the rules still allow, and the answer says which were not.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    async fn restore_purchase(
        &self,
        Parameters(PurchaseId { purchase_id }): Parameters<PurchaseId>,
    ) -> CallToolResult {
        answer(self.corg.restore_purchase(purchase_id).await)
    }

    #[tool(
        description = "Restores a return from Trash. The matches it had are confirmed again where the rules still allow, and the answer says which were not.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    async fn restore_return(
        &self,
        Parameters(ReturnId { return_id }): Parameters<ReturnId>,
    ) -> CallToolResult {
        answer(self.corg.restore_return(return_id).await)
    }
}

#[tool_handler(
    instructions = "Corg is a household's record of what it bought from Costco US, in a warehouse or online, and what it took back. These tools read and record its purchases, returns, Price Adjustments and documents as the person who connected this AI client. Amounts are whole cents and dates are like 2026-01-15. Deleting a purchase or return moves it to Trash, from where it can be restored for 30 days. No tool permanently removes a purchase or return, removes a document, reads a purchase or return again from its document, or does what only the Owner does: a person does those in Corg, in a browser."
)]
impl ServerHandler for Tools {}
