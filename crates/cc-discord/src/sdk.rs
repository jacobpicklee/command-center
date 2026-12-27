//! Discord's Social SDK, a closed library, called through its C interface. Only the helper process loads it.
//!
//! What it hands out is ours to free: texts and lists with `Discord_Free`, everything else with its own `Drop`. It calls
//! back on threads of its own, so a callback only sends a piece of [`News`].

use cc_base::{no_panic, wide};
use std::cell::UnsafeCell;
use std::ffi::c_void;
use std::path::Path;
use std::sync::OnceLock;
use std::sync::mpsc::Sender;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::core::{PCSTR, PCWSTR};

pub enum News {
    /// `Discord_Client_Status`, `Discord_Client_Error`, and more about that error.
    Status(i32, i32, i32),
    /// Whether the token was accepted.
    Token(Result<(), String>),
    /// A friend, or something about one.
    Changed,
    History(u64, Result<Vec<Message>, String>),
    /// With whom there are conversations, and the last message of each.
    Recent(Result<Vec<(u64, u64)>, String>),
    /// To whom, and the number of the message.
    Sent(u64, Result<u64, String>),
    /// New, or edited.
    Message(Message),
    Line(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Message {
    pub id: u64,
    pub author: u64,
    /// 0 outside a conversation between two.
    pub recipient: u64,
    pub text: String,
    /// Milliseconds since 1970.
    pub at: u64,
}

pub struct User {
    pub id: u64,
    pub name: String,
    /// `Discord_StatusType`.
    pub status: i32,
}

pub const READY: i32 = 3;
const BEARER: i32 = 1;
const FRIEND: i32 = 1;

#[repr(C)]
#[derive(Clone, Copy)]
struct Handle(*mut c_void);

const NOTHING: Handle = Handle(std::ptr::null_mut());

#[repr(C)]
#[derive(Clone, Copy)]
struct Text {
    ptr: *mut u8,
    size: usize,
}

const NO_TEXT: Text = Text { ptr: std::ptr::null_mut(), size: 0 };

#[repr(C)]
#[derive(Clone, Copy)]
struct Handles {
    ptr: *mut Handle,
    size: usize,
}

type Free = unsafe extern "C" fn(*mut c_void);
type OnResult = unsafe extern "C" fn(*mut Handle, *mut c_void);
type OnId = unsafe extern "C" fn(u64, *mut c_void);
type OnFriend = unsafe extern "C" fn(u64, bool, *mut c_void);
type OnStatus = unsafe extern "C" fn(i32, i32, i32, *mut c_void);
type OnList = unsafe extern "C" fn(*mut Handle, Handles, *mut c_void);
type OnSent = unsafe extern "C" fn(*mut Handle, u64, *mut c_void);

macro_rules! api {
    ($($name:ident: $symbol:literal, fn($($arg:ty),*) $(-> $ret:ty)?;)*) => {
        struct Api { $($name: unsafe extern "C" fn($($arg),*) $(-> $ret)?,)* }

        impl Api {
            /// `None` if one is missing: then it is another version.
            fn load(library: HMODULE) -> Option<Api> {
                Some(Api { $($name: unsafe {
                    let found = GetProcAddress(library, PCSTR(concat!($symbol, "\0").as_ptr()))?;
                    std::mem::transmute::<
                        unsafe extern "system" fn() -> isize,
                        unsafe extern "C" fn($($arg),*) $(-> $ret)?,
                    >(found)
                },)* })
            }
        }
    };
}

api! {
    free: "Discord_Free", fn(*mut c_void);
    own_threads: "Discord_SetFreeThreaded", fn();
    init: "Discord_Client_Init", fn(*mut Handle);
    set_app: "Discord_Client_SetApplicationId", fn(*mut Handle, u64);
    update_token: "Discord_Client_UpdateToken", fn(*mut Handle, i32, Text, OnResult, Free, *mut c_void);
    connect: "Discord_Client_Connect", fn(*mut Handle);
    on_status: "Discord_Client_SetStatusChangedCallback", fn(*mut Handle, OnStatus, Free, *mut c_void);
    on_user: "Discord_Client_SetUserUpdatedCallback", fn(*mut Handle, OnId, Free, *mut c_void);
    on_group: "Discord_Client_SetRelationshipGroupsUpdatedCallback", fn(*mut Handle, OnId, Free, *mut c_void);
    on_friend: "Discord_Client_SetRelationshipCreatedCallback", fn(*mut Handle, OnFriend, Free, *mut c_void);
    on_friend_gone: "Discord_Client_SetRelationshipDeletedCallback", fn(*mut Handle, OnFriend, Free, *mut c_void);
    on_message: "Discord_Client_SetMessageCreatedCallback", fn(*mut Handle, OnId, Free, *mut c_void);
    on_edit: "Discord_Client_SetMessageUpdatedCallback", fn(*mut Handle, OnId, Free, *mut c_void);
    me: "Discord_Client_GetCurrentUserV2", fn(*mut Handle, *mut Handle) -> bool;
    relationships: "Discord_Client_GetRelationships", fn(*mut Handle, *mut Handles);
    history: "Discord_Client_GetUserMessagesWithLimit", fn(*mut Handle, u64, i32, OnList, Free, *mut c_void);
    recent: "Discord_Client_GetUserMessageSummaries", fn(*mut Handle, OnList, Free, *mut c_void);
    summary_user: "Discord_UserMessageSummary_UserId", fn(*mut Handle) -> u64;
    summary_last: "Discord_UserMessageSummary_LastMessageId", fn(*mut Handle) -> u64;
    summary_drop: "Discord_UserMessageSummary_Drop", fn(*mut Handle);
    send: "Discord_Client_SendUserMessage", fn(*mut Handle, u64, Text, OnSent, Free, *mut c_void);
    message: "Discord_Client_GetMessageHandle", fn(*mut Handle, u64, *mut Handle) -> bool;
    showing_chat: "Discord_Client_SetShowingChat", fn(*mut Handle, bool);
    relationship_type: "Discord_RelationshipHandle_DiscordRelationshipType", fn(*mut Handle) -> i32;
    relationship_user: "Discord_RelationshipHandle_User", fn(*mut Handle, *mut Handle) -> bool;
    relationship_drop: "Discord_RelationshipHandle_Drop", fn(*mut Handle);
    user_id: "Discord_UserHandle_Id", fn(*mut Handle) -> u64;
    user_name: "Discord_UserHandle_DisplayName", fn(*mut Handle, *mut Text);
    user_status: "Discord_UserHandle_Status", fn(*mut Handle) -> i32;
    user_drop: "Discord_UserHandle_Drop", fn(*mut Handle);
    message_id: "Discord_MessageHandle_Id", fn(*mut Handle) -> u64;
    message_author: "Discord_MessageHandle_AuthorId", fn(*mut Handle) -> u64;
    message_recipient: "Discord_MessageHandle_RecipientId", fn(*mut Handle) -> u64;
    message_text: "Discord_MessageHandle_Content", fn(*mut Handle, *mut Text);
    message_at: "Discord_MessageHandle_SentTimestamp", fn(*mut Handle) -> u64;
    message_drop: "Discord_MessageHandle_Drop", fn(*mut Handle);
    succeeded: "Discord_ClientResult_Successful", fn(*mut Handle) -> bool;
    why: "Discord_ClientResult_Error", fn(*mut Handle, *mut Text);
    code: "Discord_ClientResult_ErrorCode", fn(*mut Handle) -> i32;
    result_drop: "Discord_ClientResult_Drop", fn(*mut Handle);
}

/// There is one library in a process, and it stays for as long as that.
static API: OnceLock<(Api, Sender<News>)> = OnceLock::new();

pub struct Sdk {
    api: &'static Api,
    /// Boxed, as the callbacks know its address.
    client: Box<UnsafeCell<Handle>>,
}

impl Sdk {
    /// Once in a process. `news` gets everything that happens from now on.
    pub fn load(library: &Path, app: u64, news: Sender<News>) -> Result<Sdk, String> {
        let path = wide(&library.to_string_lossy());
        let flags = LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32;
        let library = unsafe { LoadLibraryExW(PCWSTR(path.as_ptr()), None, flags) }
            .map_err(|e| format!("Discord's library is not there: {}", e.message()))?;
        let api = Api::load(library).ok_or("Discord's library is another version")?;
        if API.set((api, news)).is_err() {
            return Err("Discord's library is loaded already".into());
        }
        let Some((api, _)) = API.get() else { return Err("no library".into()) };
        let sdk = Sdk { api, client: Box::new(UnsafeCell::new(NOTHING)) };
        let (client, none) = (sdk.client.get(), std::ptr::null_mut());
        unsafe {
            (api.own_threads)();
            (api.init)(client);
            (api.set_app)(client, app);
            (api.on_status)(client, status_changed, nothing_to_free, none);
            (api.on_user)(client, changed, nothing_to_free, none);
            (api.on_group)(client, changed, nothing_to_free, none);
            (api.on_friend)(client, friend_changed, nothing_to_free, none);
            (api.on_friend_gone)(client, friend_changed, nothing_to_free, none);
            (api.on_message)(client, message_came, nothing_to_free, none);
            (api.on_edit)(client, message_came, nothing_to_free, none);
        }
        CLIENT.store(client.cast(), std::sync::atomic::Ordering::Release);
        Ok(sdk)
    }

    /// Answers with [`News::Token`].
    pub fn set_token(&self, token: &str) {
        let none = std::ptr::null_mut();
        unsafe { (self.api.update_token)(self.client.get(), BEARER, text(token), token_set, nothing_to_free, none) }
    }

    pub fn connect(&self) {
        unsafe { (self.api.connect)(self.client.get()) }
    }

    pub fn me(&self) -> Option<User> {
        let mut user = NOTHING;
        unsafe { (self.api.me)(self.client.get(), &mut user) }.then(|| self.api.take_user(user))
    }

    pub fn friends(&self) -> Vec<User> {
        let mut list = Handles { ptr: std::ptr::null_mut(), size: 0 };
        unsafe { (self.api.relationships)(self.client.get(), &mut list) };
        let mut friends = Vec::new();
        for mut one in self.api.take_list(list) {
            let mut user = NOTHING;
            unsafe {
                if (self.api.relationship_type)(&mut one) == FRIEND && (self.api.relationship_user)(&mut one, &mut user)
                {
                    friends.push(self.api.take_user(user));
                }
                (self.api.relationship_drop)(&mut one);
            }
        }
        friends
    }

    /// Answers with [`News::History`].
    pub fn read(&self, with: u64, most: i32) {
        let api = self.api;
        unsafe { (api.history)(self.client.get(), with, most, history_came, nothing_to_free, with as *mut c_void) }
    }

    /// Answers with [`News::Recent`].
    pub fn recent(&self) {
        unsafe { (self.api.recent)(self.client.get(), recent_came, nothing_to_free, std::ptr::null_mut()) }
    }

    /// Answers with [`News::Sent`]. **Somebody reads this.**
    pub fn send(&self, to: u64, message: &str) {
        let api = self.api;
        unsafe { (api.send)(self.client.get(), to, text(message), message_sent, nothing_to_free, to as *mut c_void) }
    }

    /// Discord makes no sound for a message meanwhile.
    pub fn showing_chat(&self, on: bool) {
        unsafe { (self.api.showing_chat)(self.client.get(), on) }
    }
}

/// For the callbacks that only get an id. The client is never dropped.
static CLIENT: std::sync::atomic::AtomicPtr<c_void> = std::sync::atomic::AtomicPtr::new(std::ptr::null_mut());

impl Api {
    fn take_text(&self, text: Text) -> String {
        if text.ptr.is_null() {
            return String::new();
        }
        let copy = String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(text.ptr, text.size) }).into_owned();
        unsafe { (self.free)(text.ptr.cast()) };
        copy
    }

    fn take_list(&self, list: Handles) -> Vec<Handle> {
        if list.ptr.is_null() {
            return Vec::new();
        }
        let copy = unsafe { std::slice::from_raw_parts(list.ptr, list.size) }.to_vec();
        unsafe { (self.free)(list.ptr.cast()) };
        copy
    }

    fn take_user(&self, mut user: Handle) -> User {
        let mut name = NO_TEXT;
        unsafe {
            (self.user_name)(&mut user, &mut name);
            let taken = User {
                id: (self.user_id)(&mut user),
                name: self.take_text(name),
                status: (self.user_status)(&mut user),
            };
            (self.user_drop)(&mut user);
            taken
        }
    }

    fn take_message(&self, mut message: Handle) -> Message {
        let mut text = NO_TEXT;
        unsafe {
            (self.message_text)(&mut message, &mut text);
            let taken = Message {
                id: (self.message_id)(&mut message),
                author: (self.message_author)(&mut message),
                recipient: (self.message_recipient)(&mut message),
                text: self.take_text(text),
                at: (self.message_at)(&mut message),
            };
            (self.message_drop)(&mut message);
            taken
        }
    }

    fn take_result(&self, result: *mut Handle) -> Result<(), String> {
        let Some(mut result) = (unsafe { result.as_ref() }).copied() else { return Err("no answer".into()) };
        let mut why = NO_TEXT;
        unsafe {
            let answer = if (self.succeeded)(&mut result) {
                Ok(())
            } else {
                (self.why)(&mut result, &mut why);
                Err(format!("{} ({})", self.take_text(why), (self.code)(&mut result)))
            };
            (self.result_drop)(&mut result);
            answer
        }
    }
}

fn text(text: &str) -> Text {
    Text { ptr: text.as_ptr().cast_mut(), size: text.len() } // only read
}

fn tell(news: impl FnOnce(&Api) -> Option<News>) {
    no_panic((), || {
        if let Some((api, sender)) = API.get()
            && let Some(news) = news(api)
        {
            let _ = sender.send(news);
        }
    });
}

unsafe extern "C" fn nothing_to_free(_: *mut c_void) {}

unsafe extern "C" fn status_changed(status: i32, error: i32, detail: i32, _: *mut c_void) {
    tell(|_| Some(News::Status(status, error, detail)));
}

unsafe extern "C" fn changed(_: u64, _: *mut c_void) {
    tell(|_| Some(News::Changed));
}

unsafe extern "C" fn friend_changed(_: u64, _: bool, _: *mut c_void) {
    tell(|_| Some(News::Changed));
}

unsafe extern "C" fn token_set(result: *mut Handle, _: *mut c_void) {
    tell(|api| Some(News::Token(api.take_result(result))));
}

unsafe extern "C" fn history_came(result: *mut Handle, messages: Handles, with: *mut c_void) {
    tell(|api| {
        let messages: Vec<Message> = api.take_list(messages).into_iter().map(|one| api.take_message(one)).collect();
        Some(News::History(with as u64, api.take_result(result).map(|()| messages)))
    });
}

unsafe extern "C" fn recent_came(result: *mut Handle, list: Handles, _: *mut c_void) {
    tell(|api| {
        let take = |mut one: Handle| unsafe {
            let taken = ((api.summary_user)(&mut one), (api.summary_last)(&mut one));
            (api.summary_drop)(&mut one);
            taken
        };
        let list = api.take_list(list).into_iter().map(take).collect();
        Some(News::Recent(api.take_result(result).map(|()| list)))
    });
}

unsafe extern "C" fn message_sent(result: *mut Handle, id: u64, to: *mut c_void) {
    tell(|api| Some(News::Sent(to as u64, api.take_result(result).map(|()| id))));
}

unsafe extern "C" fn message_came(id: u64, _: *mut c_void) {
    tell(|api| {
        let client: *mut Handle = CLIENT.load(std::sync::atomic::Ordering::Acquire).cast();
        let mut message = NOTHING;
        let known = !client.is_null() && unsafe { (api.message)(client, id, &mut message) };
        known.then(|| News::Message(api.take_message(message)))
    });
}
